//! The board as a mechanical object: an exact STEP assembly (board solid plus
//! one placed body per part) and a JSON description of the same geometry for
//! enclosure design. Both use one frame: millimetres, X right, Y up, Z = 0 on
//! the board's bottom face, origin at the outline's lower-left bounding corner.
//! Nothing is guessed: a part without a known height says so.
use super::land_pattern::{self, CanonicalPad};
use super::parametric_3d::{self, ParametricModel, ParametricOutcome};
use super::step::{Edge2, Loop2, Placement, ProductRef, StepWriter};
use super::step_model::StepModel;
use crate::common::footprint::{collect_part_pad_flashes, resolve_part_geometry};
use crate::common::geometry::transform_footprint_point;
use crate::ComponentFootprint;
use core_rs::{OutlineEdge, Project};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

pub const SCHEMA: &str = "air-eda.mechanical/1";
/// Canvas units per millimetre.
const UNITS: f64 = 10.0;
/// Placeholder body height where nothing better is known (as the 3D viewer).
pub const PLACEHOLDER_HEIGHT_MM: f64 = 1.0;
const DEFAULT_THICKNESS_MM: f64 = 1.6;
/// Two holes closer than this (mm) cannot both be cut as separate loops.
const HOLE_GAP_MM: f64 = 0.001;

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Through vias as drilled holes. Off by default: an enclosure does not
    /// care, and thousands of tiny holes make the file slow to open.
    pub include_vias: bool,
}

#[derive(Debug, Serialize)]
pub struct Frame {
    pub units: &'static str,
    pub x_axis: &'static str,
    pub y_axis: &'static str,
    pub z_zero: &'static str,
    /// Canvas coordinates (10 units = 1 mm, Y down) of this frame's origin.
    pub origin_canvas: [f64; 2],
    pub canvas_units_per_mm: f64,
    /// How to map back: canvas_x = origin_canvas[0] + 10 x,
    /// canvas_y = origin_canvas[1] - 10 y.
    pub to_canvas: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EdgeJson {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Arc {
        start: [f64; 2],
        end: [f64; 2],
        center: [f64; 2],
        ccw: bool,
    },
}

#[derive(Debug, Serialize)]
pub struct BoardJson {
    pub thickness_mm: f64,
    /// "stackup" | "stackup_layers" | "default"
    pub thickness_source: &'static str,
    /// "native" | "legacy_segments"
    pub outline_source: &'static str,
    pub outline: Vec<EdgeJson>,
    pub cutouts: Vec<Vec<EdgeJson>>,
    pub size_mm: [f64; 2],
}

#[derive(Debug, Clone, Serialize)]
pub struct HoleJson {
    /// "npth" | "pth" | "via"
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refdes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via_id: Option<String>,
    pub mounting: bool,
    pub center: [f64; 2],
    pub diameter_mm: f64,
    /// Overall slot length along `slot_angle_deg` (Y up); absent for round holes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot_length_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot_angle_deg: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct SkippedHole {
    #[serde(flatten)]
    pub hole: HoleJson,
    pub reason: String,
}

#[derive(Debug, Serialize)]
pub struct PartJson {
    pub part_id: String,
    pub refdes: String,
    pub footprint: String,
    /// "top" | "bottom"
    pub side: &'static str,
    /// The footprint origin (KiCad origin when known, else its centre).
    pub origin: [f64; 2],
    /// The editor's rotation value (clockwise as seen from the top; a bottom
    /// part is mirrored after rotating). `x_axis`/`z_axis` state the result.
    pub rotation_deg: f64,
    /// World directions of the footprint's local X (right) and Z (away from
    /// the board face); together with `origin` they fix the part frame.
    pub x_axis: [f64; 3],
    pub z_axis: [f64; 3],
    pub locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_reason: Option<String>,
    /// "model" | "parametric" | "none" | "box" | "missing_footprint"
    pub geometry: &'static str,
    /// Parametric package family when `geometry == "parametric"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parametric_family: Option<&'static str>,
    /// The embedded 3D model (content hash), when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// Why the part has no model, or why its model has no bounds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_note: Option<String>,
    /// World bounds of the exported body.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body_bounds: Option<[[f64; 3]; 2]>,
    /// Height above (top) or below (bottom) the board face; null = unknown.
    pub height_mm: Option<f64>,
    /// "model": from the part's 3D model (never less than the real part);
    /// "declared": from a datasheet height a contributor recorded (with its
    /// document), which is taller than the model or stands in for one;
    /// "unknown": the exported body height is a placeholder, not the part.
    pub height_source: &'static str,
    /// "contributed" when the model or declared height is a shared
    /// contribution; absent for the bundled KiCad pack (or no model), so
    /// exports made before contributions existed keep their fingerprint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_source: Option<&'static str>,
    /// The shared contribution used for this part, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contribution: Option<ContributionTag>,
    /// How far the part reaches past the opposite board face (leads of a
    /// through-hole part), when its model is bounded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protrusion_other_side_mm: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// A part's 3D model as the bundled library knows it (KiCad conventions:
/// offset in mm, rotation in degrees, applied as T * Rz(-z) * Ry(-y) * Rx(-x)).
#[derive(Clone, Debug)]
pub struct ModelRef {
    pub id: String,
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    pub rotate: [f64; 3],
}

/// Where 3D models come from.
pub trait ModelLibrary {
    /// The model for a library footprint reference in a bundled model pack.
    fn footprint_model(&self, footprint_ref: &str) -> Option<ModelRef>;
    /// The model id for an imported footprint's original model path in a bundled pack.
    fn source_model(&self, source_path: &str) -> Option<String>;
    /// The model file.
    fn read(&self, id: &str) -> Option<Vec<u8>>;
    /// A shared or user-authored contribution for this footprint name and land pattern.
    /// Always takes precedence over locally installed/cached official KiCad models.
    fn contribution(&self, _name: &str, _fingerprint: &str) -> Option<Contribution> {
        None
    }
    /// Locally installed or cached official KiCad STEP model (desktop Layer 3),
    /// consulted only after bundled packs and user/shared contributions.
    fn official_footprint_model(&self, _footprint_ref: &str) -> Option<ModelRef> {
        None
    }
    /// Locally installed or cached official KiCad STEP model for an imported source path.
    fn official_source_model(&self, _source_path: &str) -> Option<String> {
        None
    }
}

/// A shared 3D model and/or datasheet height for one footprint, keyed by
/// its library name and land-pattern fingerprint. `pads` is the land
/// pattern the model was authored against (mm, Y up, about the origin).
#[derive(Clone, Debug)]
pub struct Contribution {
    pub id: String,
    pub revision: u64,
    pub review_status: String,
    pub pads: Vec<CanonicalPad>,
    pub model: Option<ModelRef>,
    pub declared_height_mm: Option<f64>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ContributionTag {
    pub id: String,
    pub revision: u64,
    pub review_status: String,
}

impl Contribution {
    pub fn tag(&self) -> ContributionTag {
        ContributionTag {
            id: self.id.clone(),
            revision: self.revision,
            review_status: self.review_status.clone(),
        }
    }
}

/// A footprint as shared models identify it.
#[derive(Clone, Debug)]
pub struct FootprintIdentity {
    /// The library name: the reference itself, or for a KiCad import the
    /// name the import recorded (None: not recorded).
    pub name: Option<String>,
    /// True for a KiCad import (one definition per placed instance).
    pub imported: bool,
    /// The stored pads (mm, Y up, about the origin), as stored.
    pub pads: Vec<CanonicalPad>,
    pub fingerprint: String,
}

/// How shared models name and fingerprint a stored footprint.
pub fn footprint_identity(
    footprint_ref: &str,
    entry: &ComponentFootprint,
) -> Option<FootprintIdentity> {
    let model = entry.footprint_model.as_ref()?;
    let origin = entry
        .origin
        .unwrap_or([model.width / 2.0, model.height / 2.0]);
    let pads = land_pattern::canonical_pads(model, origin, false);
    let imported = footprint_ref.trim().starts_with("KiCad:");
    let name = if imported {
        entry.source_footprint.clone()
    } else {
        Some(footprint_ref.trim().to_string())
    };
    Some(FootprintIdentity {
        fingerprint: land_pattern::fingerprint(&pads),
        name,
        imported,
        pads,
    })
}

/// The model a part gets, and from where.
#[derive(Clone, Debug)]
pub struct ModelChoice {
    /// (model, source rotation in degrees, whether the stored footprint
    /// geometry is mirrored), or why there is no model.
    pub model: Result<(ModelRef, f64, bool), String>,
    pub source: Option<&'static str>,
    /// The shared contribution that matched the footprint, if any (it may
    /// carry only a declared height).
    pub contribution: Option<Contribution>,
}

/// Choose a part's model as the export, the checks and the 3D viewer all
/// do: an imported footprint's own (bundled) source model, else the
/// library footprint's bundled model, else a shared contribution for its
/// name and land pattern, registered onto this instance's pads.
pub fn choose_model(
    part: &core_rs::BoardPart,
    library: &HashMap<String, ComponentFootprint>,
    models: Option<&dyn ModelLibrary>,
) -> ModelChoice {
    let entry = footprint_entry(&part.footprint_ref, library);
    let imported = entry.and_then(|e| e.model_3d.as_ref());
    let xyz = |m: &serde_json::Value, key: &str, default: f64| {
        let v = &m[key];
        [0, 1, 2].map(|k| v[k].as_f64().unwrap_or(default))
    };
    let Some(lib) = models else {
        return ModelChoice {
            model: Err("no 3D model library is configured".into()),
            source: None,
            contribution: None,
        };
    };
    let bundled: Result<(ModelRef, f64, bool), String> = match imported {
        Some(m) => lib
            .source_model(m["source_path"].as_str().unwrap_or(""))
            .map(|id| {
                (
                    ModelRef {
                        id,
                        offset: xyz(m, "offset", 0.0),
                        scale: xyz(m, "scale", 1.0),
                        rotate: xyz(m, "rotate", 0.0),
                    },
                    m["source_rotation"].as_f64().unwrap_or(0.0),
                    m["source_back"].as_bool().unwrap_or(false),
                )
            })
            .ok_or_else(|| {
                "the imported footprint's model is not in the bundled library".to_string()
            }),
        None => lib
            .footprint_model(&part.footprint_ref)
            .map(|r| (r, 0.0, false))
            .ok_or_else(|| "the library has no 3D model for this footprint".to_string()),
    };
    if bundled.is_ok() {
        return ModelChoice {
            model: bundled,
            source: Some("bundled"),
            contribution: None,
        };
    }
    let identity = entry.and_then(|e| footprint_identity(&part.footprint_ref, e));
    // An import whose library name is recorded gets that library
    // footprint's bundled model, when the two land patterns are the same.
    let mirrored = identity.as_ref().is_some_and(|i| i.imported) && is_back(part) && !part.flipped;
    if let Some(id) = identity.as_ref().filter(|i| i.imported) {
        let named = id.name.as_deref().and_then(|name| {
            let model = lib.footprint_model(name)?;
            let source = footprint_identity(name, footprint_entry(name, library)?)?;
            (source.fingerprint == id.fingerprint).then_some((model, source))
        });
        if let Some((model, source)) = named {
            if let Some(r) = land_pattern::register(&source.pads, &id.pads, mirrored)
                .filter(|r| r.mirror == mirrored)
            {
                return ModelChoice {
                    model: Ok((model, r.rotation_deg, r.mirror)),
                    source: Some("bundled"),
                    contribution: None,
                };
            }
        }
    }
    let contribution = identity.as_ref().and_then(|id| {
        id.name
            .as_deref()
            .and_then(|name| lib.contribution(name, &id.fingerprint))
    });
    let find_official = || -> Option<(ModelRef, f64, bool)> {
        match imported {
            Some(m) => lib
                .official_source_model(m["source_path"].as_str().unwrap_or(""))
                .map(|id| {
                    (
                        ModelRef {
                            id,
                            offset: xyz(m, "offset", 0.0),
                            scale: xyz(m, "scale", 1.0),
                            rotate: xyz(m, "rotate", 0.0),
                        },
                        m["source_rotation"].as_f64().unwrap_or(0.0),
                        m["source_back"].as_bool().unwrap_or(false),
                    )
                }),
            None => lib
                .official_footprint_model(&part.footprint_ref)
                .map(|r| (r, 0.0, false)),
        }
    };
    let (Some(identity), Some(found)) = (identity, contribution) else {
        // Layer 3 (desktop): locally installed or cached official KiCad STEP,
        // consulted only when neither a bundled pack nor a user/shared contribution matched.
        if let Some(found_official) = find_official() {
            return ModelChoice {
                model: Ok(found_official),
                source: Some("official"),
                contribution: None,
            };
        }
        return ModelChoice {
            model: bundled,
            source: None,
            contribution: None,
        };
    };
    let model = match &found.model {
        None => match find_official() {
            Some(found_official) => Ok(found_official),
            None => Err(
                "no 3D model: the shared contribution for this footprint records only its height"
                    .to_string(),
            ),
        },
        Some(model) => {
            // Imports carry their side's mirror in the pad geometry.
            match land_pattern::register(&found.pads, &identity.pads, mirrored) {
                None => Err(format!(
                    "the shared model {} does not line up with this footprint's pads",
                    found.id
                )),
                Some(r) if r.mirror != mirrored => Err(format!(
                    "the shared model {} fits only the mirror image of this footprint",
                    found.id
                )),
                Some(r) => Ok((model.clone(), r.rotation_deg, r.mirror)),
            }
        }
    };
    ModelChoice {
        source: Some("contributed"),
        model,
        contribution: Some(found),
    }
}

/// A design-intent keep-out as the enclosure sees it.
#[derive(Debug, Serialize)]
pub struct ZoneJson {
    pub id: String,
    /// "top" | "bottom" | "both"
    pub side: &'static str,
    pub polygon: Vec<[f64; 2]>,
    pub forbid_parts: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_height_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Summary {
    pub parts: usize,
    pub parts_with_model: usize,
    pub parts_as_parametric: usize,
    pub parts_without_body: usize,
    pub parts_as_placeholder_box: usize,
    pub parts_without_footprint: usize,
    pub holes: usize,
    pub skipped_holes: usize,
}

#[derive(Debug, Serialize)]
pub struct MechanicalJson {
    pub schema: &'static str,
    pub project_id: String,
    pub project_name: String,
    /// SHA-256 of the mechanical content (frame, board, holes, parts).
    /// Constraints written against this export must quote it back.
    pub mechanical_fingerprint: String,
    pub frame: Frame,
    pub board: BoardJson,
    pub holes: Vec<HoleJson>,
    pub skipped_holes: Vec<SkippedHole>,
    pub parts: Vec<PartJson>,
    /// The board's keep-outs on the outer sides (not part of the
    /// fingerprint: they are intent, not geometry). `mech-…` ones belong to
    /// mechanical constraints imports.
    pub zones: Vec<ZoneJson>,
    pub summary: Summary,
    /// SHA-256 of the STEP file produced together with this description.
    pub step_sha256: String,
}

#[derive(Debug)]
pub struct MechanicalExport {
    pub json: MechanicalJson,
    pub step: String,
}

fn round6(v: f64) -> f64 {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

fn r2(p: [f64; 2]) -> [f64; 2] {
    [round6(p[0]), round6(p[1])]
}

fn edge_json(e: &Edge2) -> EdgeJson {
    match *e {
        Edge2::Line { a, b } => EdgeJson::Line {
            start: r2(a),
            end: r2(b),
        },
        Edge2::Arc { a, b, center, ccw } => EdgeJson::Arc {
            start: r2(a),
            end: r2(b),
            center: r2(center),
            ccw,
        },
    }
}

fn close(a: [f64; 2], b: [f64; 2], eps: f64) -> bool {
    (a[0] - b[0]).abs() <= eps && (a[1] - b[1]).abs() <= eps
}

/// Canvas (Y down) to absolute millimetres (Y up), before the origin shift.
fn mm(p: [f64; 2]) -> [f64; 2] {
    [p[0] / UNITS, -p[1] / UNITS]
}

fn native_loop(edges: &[OutlineEdge]) -> Loop2 {
    let mut out = Vec::new();
    for edge in edges {
        match *edge {
            OutlineEdge::Line { start, end } => out.push(Edge2::Line {
                a: mm(start),
                b: mm(end),
            }),
            OutlineEdge::Arc {
                start,
                end,
                center,
                clockwise,
            } => {
                // `board_outline.rs` marks visually clockwise canvas arcs as `clockwise = true`.
                // Negating Y (`mm()` maps Y-down canvas to Y-up mechanical mm) maps screen-top
                // to math-top, so a visually clockwise arc stays clockwise (`ccw = false`) in Y-up.
                let (a, b, c, ccw) = (mm(start), mm(end), mm(center), !clockwise);
                if close(a, b, 1e-9) {
                    let mid = [2.0 * c[0] - a[0], 2.0 * c[1] - a[1]];
                    out.push(Edge2::Arc {
                        a,
                        b: mid,
                        center: c,
                        ccw,
                    });
                    out.push(Edge2::Arc {
                        a: mid,
                        b: a,
                        center: c,
                        ccw,
                    });
                } else {
                    out.push(Edge2::Arc {
                        a,
                        b,
                        center: c,
                        ccw,
                    });
                }
            }
        }
    }
    Loop2(out)
}

/// Chain legacy `board_outline` segments into closed loops.
fn legacy_loops(project: &Project) -> Result<Vec<Loop2>, String> {
    // Same endpoint tolerance as the DRC's outline chaining (0.05 mm).
    let eps = 0.5;
    let mut segments: Vec<([f64; 2], [f64; 2])> = project
        .board
        .traces
        .iter()
        .filter(|t| t.layer == "board_outline")
        .map(|t| ([t.x1, t.y1], [t.x2, t.y2]))
        .filter(|(a, b)| !close(*a, *b, 1e-9))
        .collect();
    let mut loops = Vec::new();
    while let Some((first_a, first_b)) = segments.pop() {
        let mut points = vec![first_a, first_b];
        loop {
            let last = *points.last().unwrap();
            if points.len() > 2 && close(last, points[0], eps) {
                points.pop();
                break;
            }
            let Some(index) = segments
                .iter()
                .position(|(a, b)| close(*a, last, eps) || close(*b, last, eps))
            else {
                return Err(format!(
                    "the board outline is not closed near ({:.3}, {:.3}) mm",
                    last[0] / UNITS,
                    last[1] / UNITS
                ));
            };
            let (a, b) = segments.swap_remove(index);
            points.push(if close(a, last, eps) { b } else { a });
        }
        if points.len() < 3 {
            return Err("a board outline loop has fewer than three corners".into());
        }
        let n = points.len();
        loops.push(Loop2(
            (0..n)
                .map(|i| Edge2::Line {
                    a: mm(points[i]),
                    b: mm(points[(i + 1) % n]),
                })
                .collect(),
        ));
    }
    Ok(loops)
}

fn inside(polygon: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut odd = false;
    let n = polygon.len();
    for i in 0..n {
        let (a, b) = (polygon[i], polygon[(i + n - 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            odd = !odd;
        }
    }
    odd
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

/// A hole as a capsule: segment `a`–`b` swept by radius `r` (a = b: round).
#[derive(Clone, Copy)]
struct Capsule {
    a: [f64; 2],
    b: [f64; 2],
    r: f64,
}

impl Capsule {
    fn of(hole: &HoleJson) -> Self {
        let r = hole.diameter_mm / 2.0;
        match (hole.slot_length_mm, hole.slot_angle_deg) {
            (Some(length), Some(angle)) => {
                let half = ((length - hole.diameter_mm) / 2.0).max(0.0);
                let (c, s) = (angle.to_radians().cos(), angle.to_radians().sin());
                let p = hole.center;
                Capsule {
                    a: [p[0] - half * c, p[1] - half * s],
                    b: [p[0] + half * c, p[1] + half * s],
                    r,
                }
            }
            _ => Capsule {
                a: hole.center,
                b: hole.center,
                r,
            },
        }
    }
    fn gap(&self, other: &Capsule) -> f64 {
        let d = [
            segment_distance(self.a, other.a, other.b),
            segment_distance(self.b, other.a, other.b),
            segment_distance(other.a, self.a, self.b),
            segment_distance(other.b, self.a, self.b),
        ]
        .into_iter()
        .fold(f64::INFINITY, f64::min);
        d - self.r - other.r
    }
    /// Smallest clearance to a sampled boundary (negative: crosses it).
    fn boundary_gap(&self, polygon: &[[f64; 2]]) -> f64 {
        let n = polygon.len();
        let mut best = f64::INFINITY;
        for i in 0..n {
            let (p, q) = (polygon[i], polygon[(i + 1) % n]);
            let d = [
                segment_distance(self.a, p, q),
                segment_distance(self.b, p, q),
                segment_distance(p, self.a, self.b),
            ]
            .into_iter()
            .fold(f64::INFINITY, f64::min);
            best = best.min(d);
        }
        best - self.r
    }
    fn min_x(&self) -> f64 {
        self.a[0].min(self.b[0]) - self.r
    }
    fn max_x(&self) -> f64 {
        self.a[0].max(self.b[0]) + self.r
    }
}

fn hole_loop(hole: &HoleJson) -> Loop2 {
    match (hole.slot_length_mm, hole.slot_angle_deg) {
        (Some(length), Some(angle)) => {
            Loop2::slot(hole.center, length, hole.diameter_mm, angle.to_radians())
        }
        _ => Loop2::circle(hole.center, hole.diameter_mm / 2.0),
    }
}

/// A placed part's rigid frame, about its footprint origin, as the pads are
/// placed (`transform_footprint_point`, the same transform the Gerber and the
/// DRC use) and on the side the part is on. A back-side part whose footprint
/// is not mirrored cannot be reached by a rotation alone: then the frame's
/// local Y is reversed and `true` says so (bodies negate their local Y).
pub fn part_frame(
    part: &core_rs::BoardPart,
    width: f64,
    height: f64,
    origin: [f64; 2],
    frame_origin: [f64; 2],
    thickness: f64,
) -> (Placement, bool) {
    let (ox, oy) = transform_footprint_point(
        width,
        height,
        part.rotation,
        part.flipped,
        origin[0],
        origin[1],
    );
    let at = [
        (part.x + ox - frame_origin[0]) / UNITS,
        (frame_origin[1] - (part.y + oy)) / UNITS,
    ];
    let back = is_back(part);
    let (s, c) = part.rotation.to_radians().sin_cos();
    let x = if part.flipped {
        [-c, s, 0.0]
    } else {
        [c, -s, 0.0]
    };
    let z = if back { -1.0 } else { 1.0 };
    // The pads' local Y maps to (s, c); the frame's Y is z × x.
    let frame_y = [-z * x[1], z * x[0]];
    let mirror_v = frame_y[0] * s + frame_y[1] * c < 0.0;
    (
        Placement {
            origin: [at[0], at[1], if back { 0.0 } else { thickness }],
            x,
            z: [0.0, 0.0, z],
        },
        mirror_v,
    )
}

/// The side the editor and the pad layers put the part on.
pub fn is_back(part: &core_rs::BoardPart) -> bool {
    part.layer == "back" || part.flipped
}

type Affine = [[f64; 4]; 3];

fn affine_identity() -> Affine {
    [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]
}

fn affine_mul(a: &Affine, b: &Affine) -> Affine {
    let mut out = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..4 {
            out[i][j] =
                (0..3).map(|k| a[i][k] * b[k][j]).sum::<f64>() + if j == 3 { a[i][3] } else { 0.0 };
        }
    }
    out
}

fn rotation(axis: usize, degrees: f64) -> Affine {
    let (s, c) = degrees.to_radians().sin_cos();
    let mut m = affine_identity();
    let (i, j) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    m[i][i] = c;
    m[i][j] = -s;
    m[j][i] = s;
    m[j][j] = c;
    m
}

fn diagonal(d: [f64; 3]) -> Affine {
    [
        [d[0], 0.0, 0.0, 0.0],
        [0.0, d[1], 0.0, 0.0],
        [0.0, 0.0, d[2], 0.0],
    ]
}

fn translation(t: [f64; 3]) -> Affine {
    let mut m = affine_identity();
    for k in 0..3 {
        m[k][3] = t[k];
    }
    m
}

fn to_placement(m: &Affine) -> Placement {
    Placement {
        origin: [m[0][3], m[1][3], m[2][3]],
        x: [m[0][0], m[1][0], m[2][0]],
        z: [m[0][2], m[1][2], m[2][2]],
    }
}

fn affine_box(m: &Affine, b: &[[f64; 3]; 2]) -> [[f64; 3]; 2] {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for x in [b[0][0], b[1][0]] {
        for y in [b[0][1], b[1][1]] {
            for z in [b[0][2], b[1][2]] {
                for i in 0..3 {
                    let v = m[i][0] * x + m[i][1] * y + m[i][2] * z + m[i][3];
                    lo[i] = lo[i].min(v);
                    hi[i] = hi[i].max(v);
                }
            }
        }
    }
    [lo, hi]
}

/// Where a part's 3D model goes, as KiCad places it: footprint origin, the
/// part's rotation and flip, then (for an imported footprint) the source
/// footprint's own orientation and back-side flip (a rotation of 180° about
/// X), then the model's offset and rotation. Every factor is a rotation, so
/// the result is a rigid placement.
fn model_transform(
    origin_xy: [f64; 2],
    part: &core_rs::BoardPart,
    source_rotation: f64,
    source_back: bool,
    model: &ModelRef,
    thickness: f64,
) -> Affine {
    let flip = diagonal([-1.0, 1.0, -1.0]);
    let back_flip = diagonal([1.0, -1.0, -1.0]);
    let mut m = rotation(2, -part.rotation);
    if part.flipped {
        m = affine_mul(&m, &flip);
    }
    m = affine_mul(&m, &rotation(2, source_rotation));
    if source_back {
        m = affine_mul(&m, &back_flip);
    }
    m = affine_mul(&m, &translation(model.offset));
    for (axis, angle) in [
        (2, model.rotate[2]),
        (1, model.rotate[1]),
        (0, model.rotate[0]),
    ] {
        m = affine_mul(&m, &rotation(axis, -angle));
    }
    // Sit on the face the model points away from.
    let face = if m[2][2] < 0.0 { 0.0 } else { thickness };
    affine_mul(&translation([origin_xy[0], origin_xy[1], face]), &m)
}

/// A model's bounds in its footprint's own frame (mm about the footprint
/// origin, Y up, Z up from the board face), placed by its offset and
/// rotation as KiCad places it.
pub fn model_local_bounds(model: &ModelRef, bounds: &[[f64; 3]; 2]) -> [[f64; 3]; 2] {
    let mut m = translation(model.offset);
    for (axis, angle) in [
        (2, model.rotate[2]),
        (1, model.rotate[1]),
        (0, model.rotate[0]),
    ] {
        m = affine_mul(&m, &rotation(axis, -angle));
    }
    affine_box(&m, bounds)
}

fn apply(p: &Placement, l: [f64; 3]) -> [f64; 3] {
    // y image = z × x
    let y = [
        p.z[1] * p.x[2] - p.z[2] * p.x[1],
        p.z[2] * p.x[0] - p.z[0] * p.x[2],
        p.z[0] * p.x[1] - p.z[1] * p.x[0],
    ];
    [0, 1, 2].map(|k| p.origin[k] + l[0] * p.x[k] + l[1] * y[k] + l[2] * p.z[k])
}

fn thickness(project: &Project) -> (f64, &'static str) {
    match &project.board.stackup {
        Some(s) if s.board_thickness_mm.is_some_and(|t| t > 0.0) => {
            (s.board_thickness_mm.unwrap(), "stackup")
        }
        Some(s) if s.laminated_thickness_mm() > 0.0 => {
            (s.laminated_thickness_mm(), "stackup_layers")
        }
        _ => (DEFAULT_THICKNESS_MM, "default"),
    }
}

/// The library entry a part resolves to, as `resolve_part_geometry` finds it.
pub fn footprint_entry<'a>(
    footprint_ref: &str,
    library: &'a HashMap<String, ComponentFootprint>,
) -> Option<&'a ComponentFootprint> {
    let trimmed = footprint_ref.trim();
    library
        .get(trimmed)
        .filter(|e| e.footprint_model.is_some())
        .or_else(|| {
            library.values().find(|e| {
                e.footprint_model.is_some()
                    && e.footprint_ref
                        .as_deref()
                        .is_some_and(|r| r.eq_ignore_ascii_case(trimmed))
            })
        })
}

/// What a model contributes to a part: its bounds, or why there are none.
#[derive(Clone, Debug)]
pub struct ModelInfo {
    pub bounds: Option<[[f64; 3]; 2]>,
    pub bounds_note: Option<String>,
}

/// One part as a mechanical body, in the export frame.
#[derive(Clone, Debug)]
pub struct PartBody {
    pub back: bool,
    pub frame: Placement,
    pub mirror_v: bool,
    pub model: Option<(ModelRef, Affine)>,
    /// Multi-solid parametric 3D model when no external STEP is attached.
    pub parametric: Option<ParametricModel>,
    /// True for non-populated mechanical features (mounting holes, fiducials, test points).
    pub non_physical: bool,
    /// Placeholder box corners in the part frame (when there is no model).
    pub placeholder: Option<([f64; 2], [f64; 2])>,
    pub model_note: Option<String>,
    pub notes: Vec<String>,
    pub body_bounds: Option<[[f64; 3]; 2]>,
    pub height: Option<f64>,
    /// "model" | "declared" | "unknown" (see `PartJson::height_source`).
    pub height_source: &'static str,
    /// The placeholder box's height (mm): a declared height, else 1 mm.
    pub box_height: f64,
    pub protrusion: Option<f64>,
    pub model_source: Option<&'static str>,
    pub contribution: Option<ContributionTag>,
}

/// Resolve a part's body: its model when the library has one (placed as
/// KiCad places it), else a placeholder box. `info` reads a model's bounds
/// (and may keep the parsed model for embedding). `None`: no footprint.
pub fn resolve_part(
    part: &core_rs::BoardPart,
    library: &HashMap<String, ComponentFootprint>,
    models: Option<&dyn ModelLibrary>,
    info: &mut dyn FnMut(&ModelRef) -> Result<ModelInfo, String>,
    frame_origin: [f64; 2],
    thickness: f64,
) -> Option<PartBody> {
    let geometry = resolve_part_geometry(&part.footprint_ref, library)?;
    let entry = footprint_entry(&part.footprint_ref, library);
    let origin = entry
        .and_then(|e| e.origin)
        .unwrap_or([geometry.width / 2.0, geometry.height / 2.0]);
    let back = is_back(part);
    let (frame, mirror_v) = part_frame(
        part,
        geometry.width,
        geometry.height,
        origin,
        frame_origin,
        thickness,
    );
    let mut body = PartBody {
        back,
        frame,
        mirror_v,
        model: None,
        parametric: None,
        non_physical: false,
        placeholder: None,
        model_note: None,
        notes: Vec::new(),
        body_bounds: None,
        height: None,
        height_source: "unknown",
        box_height: PLACEHOLDER_HEIGHT_MM,
        protrusion: None,
        model_source: None,
        contribution: None,
    };
    let choice = choose_model(part, library, models);
    let declared = choice
        .contribution
        .as_ref()
        .and_then(|c| c.declared_height_mm)
        .filter(|h| h.is_finite() && *h > 0.0);
    body.model_source = choice.source;
    body.contribution = choice.contribution.as_ref().map(Contribution::tag);
    let chosen = choice.model.and_then(|(model, rotation, source_back)| {
        if model.scale.iter().any(|v| (v - 1.0).abs() > 1e-9) {
            return Err(format!(
                "model scale {:?} cannot be placed rigidly",
                model.scale
            ));
        }
        if model
            .offset
            .iter()
            .chain(&model.rotate)
            .any(|v| !v.is_finite())
        {
            return Err("model placement is not finite".into());
        }
        let found = info(&model)?;
        Ok((model, rotation, source_back, found))
    });
    match chosen {
        Ok((model, source_rotation, source_back, found)) => {
            // A library footprint on the back that the editor did not mirror:
            // the model goes on the back as KiCad flips it, but the pads are
            // the front pattern.
            let unmirrored = back && !part.flipped && !source_back;
            if unmirrored {
                body.notes.push(
                    "on the back without a mirrored footprint: pads keep the front pattern, the model is flipped".into(),
                );
            }
            let m = model_transform(
                [frame.origin[0], frame.origin[1]],
                part,
                source_rotation,
                source_back || unmirrored,
                &model,
                thickness,
            );
            let model_back = m[2][2] < 0.0;
            if model_back != back {
                body.notes.push(format!(
                    "the model ends up on the {} side while the part is on the {}",
                    if model_back { "bottom" } else { "top" },
                    if back { "bottom" } else { "top" }
                ));
            }
            match found.bounds {
                Some(b) => {
                    let w = affine_box(&m, &b);
                    let (height, beyond) = if model_back {
                        (-w[0][2], w[1][2] - thickness)
                    } else {
                        (w[1][2] - thickness, -w[0][2])
                    };
                    body.body_bounds = Some(w);
                    let height = height.max(0.0);
                    // A datasheet height above the model's wins: the model
                    // must never make a part look shorter than it is.
                    match declared {
                        Some(d) if d > height => {
                            body.height = Some(d);
                            body.height_source = "declared";
                            body.notes.push(format!(
                                "the declared height {d} mm exceeds the model's {:.3} mm",
                                height
                            ));
                        }
                        _ => {
                            body.height = Some(height);
                            body.height_source = "model";
                        }
                    }
                    if beyond > 1e-6 {
                        body.protrusion = Some(beyond);
                    }
                }
                None => {
                    body.model_note = found.bounds_note;
                    if let Some(d) = declared {
                        body.height = Some(d);
                        body.height_source = "declared";
                    }
                }
            }
            body.model = Some((model, m));
        }
        Err(note) => {
            let source_fp = entry.and_then(|e| e.source_footprint.as_deref());
            let outcome = match entry.and_then(|e| e.footprint_model.as_ref()) {
                Some(fm) => parametric_3d::generate(&part.footprint_ref, source_fp, fm, origin),
                None => ParametricOutcome::Unknown,
            };
            match outcome {
                ParametricOutcome::None => {
                    body.non_physical = true;
                    body.height = Some(0.0);
                    body.height_source = "none";
                }
                ParametricOutcome::Model(mut pmodel) => {
                    if mirror_v {
                        pmodel = pmodel.mirrored_y();
                    }
                    if let Some(d) = declared {
                        pmodel.scale_height_to(d);
                        body.height = Some(d);
                        body.height_source = "declared";
                    } else {
                        body.height = Some(pmodel.height_mm);
                        body.height_source = "parametric";
                    }
                    let pb = pmodel.bounds;
                    let (mut wmin, mut wmax) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                    for x in [pb[0][0], pb[1][0]] {
                        for y in [pb[0][1], pb[1][1]] {
                            for z in [pb[0][2], pb[1][2]] {
                                let w = apply(&frame, [x, y, z]);
                                for k in 0..3 {
                                    wmin[k] = wmin[k].min(w[k]);
                                    wmax[k] = wmax[k].max(w[k]);
                                }
                            }
                        }
                    }
                    body.body_bounds = Some([wmin, wmax]);
                    let beyond = if back {
                        wmax[2] - thickness
                    } else {
                        -wmin[2]
                    };
                    if beyond > 1e-6 {
                        body.protrusion = Some(beyond);
                    }
                    body.parametric = Some(pmodel);
                }
                ParametricOutcome::Unknown => {
                    body.model_note = Some(note);
                    if let Some(d) = declared {
                        body.height = Some(d);
                        body.height_source = "declared";
                        body.box_height = d;
                    }
                    let b = &geometry.body;
                    let (bx, by, bw, bh) = if b.width > 0.0 && b.height > 0.0 {
                        (b.x, b.y, b.width, b.height)
                    } else {
                        (0.0, 0.0, geometry.width, geometry.height)
                    };
                    // Body corners in the part frame: X right, Y up, about the origin.
                    let mut lo = [(bx - origin[0]) / UNITS, -(by + bh - origin[1]) / UNITS];
                    let mut hi = [(bx + bw - origin[0]) / UNITS, -(by - origin[1]) / UNITS];
                    if mirror_v {
                        (lo[1], hi[1]) = (-hi[1], -lo[1]);
                    }
                    if hi[0] - lo[0] > 1e-6 && hi[1] - lo[1] > 1e-6 {
                        let (mut wmin, mut wmax) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                        for x in [lo[0], hi[0]] {
                            for y in [lo[1], hi[1]] {
                                for z in [0.0, body.box_height] {
                                    let w = apply(&frame, [x, y, z]);
                                    for k in 0..3 {
                                        wmin[k] = wmin[k].min(w[k]);
                                        wmax[k] = wmax[k].max(w[k]);
                                    }
                                }
                            }
                        }
                        body.body_bounds = Some([wmin, wmax]);
                        body.placeholder = Some((lo, hi));
                    }
                }
            }
        }
    }
    Some(body)
}

/// The model library and a bounds cache shared by the board checks, set
/// once at startup by the server that has a model pack.
static SHARED_MODELS: std::sync::OnceLock<Box<dyn ModelLibrary + Send + Sync>> =
    std::sync::OnceLock::new();
static SHARED_BOUNDS: std::sync::LazyLock<
    std::sync::Mutex<HashMap<String, Result<ModelInfo, String>>>,
> = std::sync::LazyLock::new(Default::default);

pub fn set_shared_model_library(library: Box<dyn ModelLibrary + Send + Sync>) {
    let _ = SHARED_MODELS.set(library);
}

pub fn shared_model_library() -> Option<&'static dyn ModelLibrary> {
    SHARED_MODELS.get().map(|b| b.as_ref() as &dyn ModelLibrary)
}

/// Model bounds through the shared cache (only bounds are kept, never the
/// model itself).
pub fn shared_model_info(models: &dyn ModelLibrary, model: &ModelRef) -> Result<ModelInfo, String> {
    if let Some(hit) = SHARED_BOUNDS
        .lock()
        .ok()
        .and_then(|c| c.get(&model.id).cloned())
    {
        return hit;
    }
    let result = models
        .read(&model.id)
        .ok_or_else(|| "the model file is missing".to_string())
        .and_then(|bytes| {
            StepModel::parse(&String::from_utf8_lossy(&bytes))
                .map(|m| ModelInfo {
                    bounds: m.bounds,
                    bounds_note: m.bounds_note,
                })
                .map_err(|e| format!("the model file cannot be read: {e}"))
        });
    if let Ok(mut cache) = SHARED_BOUNDS.lock() {
        cache.insert(model.id.clone(), result.clone());
    }
    result
}

/// The project's finished board thickness, as exported.
pub fn board_thickness_mm(project: &Project) -> f64 {
    thickness(project).0
}

pub fn export(
    project: &Project,
    library: &HashMap<String, ComponentFootprint>,
    models: Option<&dyn ModelLibrary>,
    options: Options,
) -> Result<MechanicalExport, String> {
    // ── Outline ────────────────────────────────────────────────────────────
    let (mut loops, outline_source) = match &project.board.outline {
        Some(outline) => (vec![native_loop(&outline.edges()?)], "native"),
        None if project
            .board
            .traces
            .iter()
            .any(|t| t.layer == "board_outline") =>
        {
            (legacy_loops(project)?, "legacy_segments")
        }
        None => {
            return Err("the board has no outline: set one with set_board_outline first".into())
        }
    };
    loops.sort_by(|a, b| b.signed_area().abs().total_cmp(&a.signed_area().abs()));
    let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for e in &loops[0].0 {
        e.extend_bounds(&mut min, &mut max);
    }
    let shift = |p: [f64; 2]| [p[0] - min[0], p[1] - min[1]];
    let shift_edge = |e: &Edge2| match *e {
        Edge2::Line { a, b } => Edge2::Line {
            a: shift(a),
            b: shift(b),
        },
        Edge2::Arc { a, b, center, ccw } => Edge2::Arc {
            a: shift(a),
            b: shift(b),
            center: shift(center),
            ccw,
        },
    };
    let loops: Vec<Loop2> = loops
        .iter()
        .map(|l| Loop2(l.0.iter().map(shift_edge).collect()))
        .collect();
    let outer = loops[0].clone();
    let outer_polygon = outer.polygon();
    let cutouts: Vec<Loop2> = loops[1..].to_vec();
    let cutout_polygons: Vec<Vec<[f64; 2]>> = cutouts.iter().map(Loop2::polygon).collect();
    for polygon in &cutout_polygons {
        if !polygon.iter().all(|p| inside(&outer_polygon, *p)) {
            return Err("a board outline loop lies outside or across the outer profile".into());
        }
    }
    // Frame origin in canvas coordinates: the lower-left corner (Y up).
    let frame_origin = [min[0] * UNITS, -min[1] * UNITS];
    let (thickness, thickness_source) = thickness(project);
    let to_frame = |x: f64, y: f64| [(x - frame_origin[0]) / UNITS, (frame_origin[1] - y) / UNITS];

    // ── Holes ──────────────────────────────────────────────────────────────
    let mut candidates = Vec::new();
    for (flash, _) in collect_part_pad_flashes(project, library) {
        if !flash.plated {
            continue; // not drilled
        }
        let diameter = flash.hole_width.min(flash.hole_height) / UNITS;
        let long = flash.hole_width.max(flash.hole_height) / UNITS;
        let slot = (flash.hole_width - flash.hole_height).abs() > 0.01;
        candidates.push(HoleJson {
            kind: if flash.npth { "npth" } else { "pth" },
            refdes: Some(flash.refdes.clone()),
            pin: Some(flash.pin.clone()),
            via_id: None,
            mounting: flash.mechanical,
            center: r2(to_frame(flash.cx, flash.cy)),
            diameter_mm: round6(diameter),
            // Canvas angles turn the other way once Y points up.
            slot_length_mm: slot.then(|| round6(long)),
            slot_angle_deg: slot.then(|| round6((-flash.hole_angle).rem_euclid(180.0))),
        });
    }
    if options.include_vias {
        for via in project.board.vias.iter().filter(|v| v.is_through()) {
            let drill = if via.drill > 0.0 { via.drill } else { 5.0 };
            candidates.push(HoleJson {
                kind: "via",
                refdes: None,
                pin: None,
                via_id: Some(via.id.clone()),
                mounting: false,
                center: r2(to_frame(via.x, via.y)),
                diameter_mm: round6(drill / UNITS),
                slot_length_mm: None,
                slot_angle_deg: None,
            });
        }
    }
    let mut holes: Vec<HoleJson> = Vec::new();
    let mut skipped = Vec::new();
    // Sweep by x so the pairwise overlap test stays near-linear.
    let mut order: Vec<usize> = (0..candidates.len()).collect();
    order.sort_by(|&a, &b| {
        Capsule::of(&candidates[a])
            .min_x()
            .total_cmp(&Capsule::of(&candidates[b]).min_x())
    });
    let mut accepted: Vec<Capsule> = Vec::new();
    let mut accepted_index: Vec<usize> = Vec::new();
    let mut verdicts: Vec<Option<String>> = vec![None; candidates.len()];
    for &i in &order {
        let hole = &candidates[i];
        let capsule = Capsule::of(hole);
        let reason = if hole.diameter_mm <= 0.0 || hole.diameter_mm.is_nan() {
            Some("hole has no diameter".to_string())
        } else if !inside(&outer_polygon, hole.center)
            || capsule.boundary_gap(&outer_polygon) <= HOLE_GAP_MM
        {
            Some("hole reaches the board edge".to_string())
        } else if let Some(k) = cutout_polygons
            .iter()
            .position(|c| inside(c, hole.center) || capsule.boundary_gap(c) <= HOLE_GAP_MM)
        {
            Some(format!("hole reaches board cutout {}", k + 1))
        } else {
            let mut clash = None;
            for (slot, other) in accepted.iter().enumerate().rev() {
                if other.max_x() + HOLE_GAP_MM < capsule.min_x() - 1.0 {
                    continue;
                }
                if capsule.gap(other) <= HOLE_GAP_MM {
                    let o = &candidates[accepted_index[slot]];
                    let same = o.center == hole.center
                        && o.diameter_mm == hole.diameter_mm
                        && o.slot_length_mm == hole.slot_length_mm;
                    clash = Some(if same {
                        format!("duplicate of the {} hole {}", o.kind, describe(o))
                    } else {
                        format!("touches or overlaps the {} hole {}", o.kind, describe(o))
                    });
                    break;
                }
            }
            clash
        };
        match reason {
            Some(reason) => verdicts[i] = Some(reason),
            None => {
                accepted.push(capsule);
                accepted_index.push(i);
            }
        }
    }
    for (i, hole) in candidates.into_iter().enumerate() {
        match verdicts[i].take() {
            Some(reason) => skipped.push(SkippedHole { hole, reason }),
            None => holes.push(hole),
        }
    }

    // ── Board solid ────────────────────────────────────────────────────────
    let mut writer = StepWriter::new();
    let hole_loops: Vec<Loop2> = holes.iter().map(hole_loop).collect();
    let mut all_holes = cutouts.clone();
    all_holes.extend(hole_loops);
    let board_solid = writer.prism("PCB", &outer, &all_holes, 0.0, thickness);
    writer.colour(board_solid, [0.05, 0.35, 0.15]);
    let board_product = writer.solid_product("PCB", "PCB", &[board_solid]);
    let identity = Placement {
        origin: [0.0; 3],
        z: [0.0, 0.0, 1.0],
        x: [1.0, 0.0, 0.0],
    };
    let mut children: Vec<(ProductRef, Placement, String)> =
        vec![(board_product, identity, "PCB".into())];

    // ── Parts ──────────────────────────────────────────────────────────────
    let mut parts = Vec::new();
    let mut refdes_count = BTreeMap::<&str, usize>::new();
    for part in &project.board.parts {
        *refdes_count.entry(&part.refdes).or_default() += 1;
    }
    let mut parsed: HashMap<String, Result<StepModel, String>> = HashMap::new();
    let mut box_products = BTreeMap::<String, ProductRef>::new();
    let mut parametric_products = BTreeMap::<String, ProductRef>::new();
    let mut model_products = BTreeMap::<String, ProductRef>::new();
    for part in &project.board.parts {
        let mut info = |model: &ModelRef| -> Result<ModelInfo, String> {
            let entry = parsed.entry(model.id.clone()).or_insert_with(|| {
                let bytes = models
                    .and_then(|lib| lib.read(&model.id))
                    .ok_or("the model file is missing")?;
                StepModel::parse(&String::from_utf8_lossy(&bytes))
                    .map_err(|e| format!("the model file cannot be read: {e}"))
            });
            entry
                .as_ref()
                .map(|m| ModelInfo {
                    bounds: m.bounds,
                    bounds_note: m.bounds_note.clone(),
                })
                .map_err(|e| e.clone())
        };
        let resolved = resolve_part(part, library, models, &mut info, frame_origin, thickness);
        let lock = part.lock.as_ref();
        let back = is_back(part);
        let mut json = PartJson {
            part_id: part.id.clone(),
            refdes: part.refdes.clone(),
            footprint: part.footprint_ref.clone(),
            side: if back { "bottom" } else { "top" },
            origin: [0.0, 0.0],
            rotation_deg: round6(part.rotation),
            x_axis: [0.0; 3],
            z_axis: [0.0; 3],
            locked: lock.is_some(),
            lock_reason: lock.and_then(|l| l.reason.clone()),
            geometry: "missing_footprint",
            parametric_family: None,
            model_id: None,
            model_note: None,
            body_bounds: None,
            height_mm: None,
            height_source: "unknown",
            model_source: None,
            contribution: None,
            protrusion_other_side_mm: None,
            notes: Vec::new(),
        };
        let Some(body) = resolved else {
            parts.push(json);
            continue;
        };
        let instance = if refdes_count[part.refdes.as_str()] > 1 {
            format!("{} ({})", part.refdes, part.id)
        } else {
            part.refdes.clone()
        };
        json.origin = r2([body.frame.origin[0], body.frame.origin[1]]);
        json.x_axis = body.frame.x.map(round6);
        json.z_axis = body.frame.z.map(round6);
        json.model_note = body.model_note.clone();
        json.notes = body.notes.clone();
        json.body_bounds = body
            .body_bounds
            .map(|b| [b[0].map(round6), b[1].map(round6)]);
        json.protrusion_other_side_mm = body.protrusion.map(round6);
        json.model_source = body.model_source.filter(|s| *s == "contributed");
        json.contribution = body.contribution.clone();
        if let Some(h) = body.height {
            json.height_mm = Some(round6(h));
            json.height_source = body.height_source;
        }
        if let Some((model, m)) = &body.model {
            json.geometry = "model";
            json.model_id = Some(model.id.clone());
            let product = match model_products.get(&model.id) {
                Some(p) => *p,
                None => {
                    let p = writer.embed(parsed[&model.id].as_ref().unwrap());
                    model_products.insert(model.id.clone(), p);
                    p
                }
            };
            let wrapper = writer.assembly(
                &instance,
                &instance,
                &[(product, identity, instance.clone())],
            );
            children.push((wrapper, to_placement(m), instance));
        } else if body.non_physical {
            json.geometry = "none";
        } else if let Some(pmodel) = &body.parametric {
            json.geometry = "parametric";
            json.parametric_family = Some(pmodel.family);
            let key = format!(
                "{}|{}|{:.6}",
                part.footprint_ref, body.mirror_v, pmodel.height_mm
            );
            let product = match parametric_products.get(&key) {
                Some(p) => *p,
                None => {
                    let name = part.footprint_ref.clone();
                    let p = parametric_3d::write_parametric_product(&mut writer, &name, &name, pmodel);
                    parametric_products.insert(key, p);
                    p
                }
            };
            let wrapper = writer.assembly(
                &instance,
                &instance,
                &[(product, identity, instance.clone())],
            );
            children.push((wrapper, body.frame, instance));
        } else if let Some((lo, hi)) = body.placeholder {
            json.geometry = "box";
            let key = format!(
                "{}|{:.6}|{:.6}|{:.6}|{:.6}|{:.6}",
                part.footprint_ref, lo[0], lo[1], hi[0], hi[1], body.box_height
            );
            let product = match box_products.get(&key) {
                Some(p) => *p,
                None => {
                    let name = part.footprint_ref.clone();
                    let solid =
                        writer.prism(&name, &Loop2::rect(lo, hi), &[], 0.0, body.box_height);
                    writer.colour(solid, [0.25, 0.25, 0.28]);
                    let p = writer.solid_product(&name, &name, &[solid]);
                    box_products.insert(key, p);
                    p
                }
            };
            // Each part is its own product named by its instance, holding the
            // shared body: CAD tools then name every occurrence after its
            // part, not after whichever part first used the shape.
            let wrapper = writer.assembly(
                &instance,
                &instance,
                &[(product, identity, instance.clone())],
            );
            children.push((wrapper, body.frame, instance));
        }
        parts.push(json);
    }

    let name = if project.name.trim().is_empty() {
        project.id.clone()
    } else {
        project.name.clone()
    };
    writer.assembly(&project.id, &name, &children);

    // ── Description ────────────────────────────────────────────────────────
    let summary = Summary {
        parts: parts.len(),
        parts_with_model: parts.iter().filter(|p| p.geometry == "model").count(),
        parts_as_parametric: parts.iter().filter(|p| p.geometry == "parametric").count(),
        parts_without_body: parts.iter().filter(|p| p.geometry == "none").count(),
        parts_as_placeholder_box: parts.iter().filter(|p| p.geometry == "box").count(),
        parts_without_footprint: parts
            .iter()
            .filter(|p| p.geometry == "missing_footprint")
            .count(),
        holes: holes.len(),
        skipped_holes: skipped.len(),
    };
    let size = [round6(max[0] - min[0]), round6(max[1] - min[1])];
    let mut json = MechanicalJson {
        schema: SCHEMA,
        project_id: project.id.clone(),
        project_name: project.name.clone(),
        mechanical_fingerprint: String::new(),
        frame: Frame {
            units: "mm",
            x_axis: "right",
            y_axis: "up (the editor canvas is Y down)",
            z_zero: "board bottom face; the top face is at thickness_mm",
            origin_canvas: [round6(frame_origin[0]), round6(frame_origin[1])],
            canvas_units_per_mm: UNITS,
            to_canvas: "canvas_x = origin_canvas[0] + 10*x; canvas_y = origin_canvas[1] - 10*y",
        },
        board: BoardJson {
            thickness_mm: round6(thickness),
            thickness_source,
            outline_source,
            outline: outer.0.iter().map(edge_json).collect(),
            cutouts: cutouts
                .iter()
                .map(|l| l.0.iter().map(edge_json).collect())
                .collect(),
            size_mm: size,
        },
        holes,
        skipped_holes: skipped,
        parts,
        zones: project
            .board
            .keepouts
            .iter()
            .filter_map(|k| {
                let top = k.layers.iter().any(|l| l == "front_copper");
                let bottom = k.layers.iter().any(|l| l == "back_copper");
                let side = match (top, bottom) {
                    (true, true) => "both",
                    (true, false) => "top",
                    (false, true) => "bottom",
                    _ => return None,
                };
                Some(ZoneJson {
                    id: k.id.clone(),
                    side,
                    polygon: k.outline.iter().map(|p| r2(to_frame(p[0], p[1]))).collect(),
                    forbid_parts: k.forbid_parts,
                    max_height_mm: k.max_component_height_mm,
                    reason: k.reason.clone(),
                })
            })
            .collect(),
        summary,
        step_sha256: String::new(),
    };
    json.mechanical_fingerprint = fingerprint(&json);
    let step = writer.finish(
        &format!("{}.step", project.id),
        &format!(
            "AIR-eda board {} mechanical {}",
            project.id, json.mechanical_fingerprint
        ),
    );
    json.step_sha256 = hex(&Sha256::digest(step.as_bytes()));
    Ok(MechanicalExport { json, step })
}

fn describe(hole: &HoleJson) -> String {
    match (&hole.refdes, &hole.pin, &hole.via_id) {
        (Some(r), Some(p), _) => format!("{r}.{p}"),
        (_, _, Some(v)) => v.clone(),
        _ => format!("at ({}, {})", hole.center[0], hole.center[1]),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hash of the mechanical content only: identity fields and the derived
/// fingerprint/hash fields are excluded, so the same board hashes the same.
pub fn fingerprint(json: &MechanicalJson) -> String {
    let value = serde_json::json!({
        "schema": json.schema,
        "frame": json.frame,
        "board": json.board,
        "holes": json.holes,
        "skipped_holes": json.skipped_holes,
        "parts": json.parts,
    });
    hex(&Sha256::digest(
        serde_json::to_vec(&value).unwrap_or_default(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(rotation: f64, flipped: bool) -> core_rs::BoardPart {
        serde_json::from_value(serde_json::json!({
            "id": "p1", "component_id": "c1", "refdes": "U1", "footprint_ref": "X",
            "x": 100.0, "y": 200.0, "rotation": rotation, "flipped": flipped,
            "layer": if flipped { "back" } else { "front" },
        }))
        .unwrap()
    }

    /// The frame must send every footprint point where the pad transform
    /// sends it (canvas → frame), on both sides, all rotations, and for a
    /// back-side part whose footprint is not mirrored.
    #[test]
    fn placement_agrees_with_the_pad_transform() {
        let (w, h) = (40.0, 20.0);
        let origin = [12.0, 7.0];
        let frame_origin = [50.0, 400.0];
        for (layer_back, flipped) in [(false, false), (true, true), (true, false)] {
            for rotation in [0.0, 90.0, 180.0, 270.0, 30.0] {
                let mut p = part(rotation, flipped);
                p.layer = if layer_back {
                    "back".into()
                } else {
                    "front".into()
                };
                let (placement, mirror_v) = part_frame(&p, w, h, origin, frame_origin, 1.6);
                assert_eq!(mirror_v, layer_back && !flipped);
                for local in [[0.0, 0.0], [40.0, 0.0], [13.0, 17.0], [40.0, 20.0]] {
                    let (lx, ly) =
                        transform_footprint_point(w, h, rotation, flipped, local[0], local[1]);
                    let expected = [
                        (p.x + lx - frame_origin[0]) / UNITS,
                        (frame_origin[1] - (p.y + ly)) / UNITS,
                    ];
                    let u = (local[0] - origin[0]) / UNITS;
                    let mut v = -(local[1] - origin[1]) / UNITS;
                    if mirror_v {
                        v = -v;
                    }
                    let got = apply(&placement, [u, v, 0.0]);
                    assert!(
                        (got[0] - expected[0]).abs() < 1e-9 && (got[1] - expected[1]).abs() < 1e-9,
                        "back={layer_back} flipped={flipped} rot={rotation} local={local:?}: {got:?} vs {expected:?}"
                    );
                    let up = apply(&placement, [u, v, 1.0]);
                    assert_eq!(
                        up[2] > got[2],
                        !layer_back,
                        "bodies grow away from the board"
                    );
                }
            }
        }
    }

    /// Model placements are rigid and land on the part's side; KiCad's
    /// back-side flip keeps X and mirrors Y.
    #[test]
    fn model_transforms_are_rotations_on_the_right_face() {
        let model = ModelRef {
            id: "m".into(),
            offset: [0.5, 0.0, 0.0],
            scale: [1.0; 3],
            rotate: [0.0, 0.0, 90.0],
        };
        for (flipped, source_rotation, source_back) in
            [(false, 0.0, false), (true, 0.0, false), (false, 30.0, true)]
        {
            let p = part(90.0, flipped);
            let m = model_transform([10.0, 20.0], &p, source_rotation, source_back, &model, 1.6);
            let r = |i: usize, j: usize| m[i][j];
            let det = r(0, 0) * (r(1, 1) * r(2, 2) - r(1, 2) * r(2, 1))
                - r(0, 1) * (r(1, 0) * r(2, 2) - r(1, 2) * r(2, 0))
                + r(0, 2) * (r(1, 0) * r(2, 1) - r(1, 1) * r(2, 0));
            assert!((det - 1.0).abs() < 1e-9);
            let back = flipped || source_back;
            assert_eq!(m[2][2] < 0.0, back);
            assert_eq!(m[2][3], if back { 0.0 } else { 1.6 });
        }
        // An imported back part at 0°: the model's +X stays +X, +Y turns to -Y.
        let p = part(0.0, false);
        let plain = ModelRef {
            id: "m".into(),
            offset: [0.0; 3],
            scale: [1.0; 3],
            rotate: [0.0; 3],
        };
        let m = model_transform([0.0, 0.0], &p, 0.0, true, &plain, 1.6);
        assert_eq!([m[0][0], m[1][1], m[2][2]], [1.0, -1.0, -1.0]);
    }

    /// A 6 x 4 mm footprint, origin off-centre, with a Ø1 mm NPTH at its
    /// left and a 1.6 x 0.6 mm plated slot at its right.
    fn footprint() -> serde_json::Value {
        serde_json::json!({
            "ref": "T:MH", "units": "canvas", "width": 60.0, "height": 40.0, "origin": [20.0, 20.0],
            "body": {"x": 0.0, "y": 0.0, "width": 60.0, "height": 40.0},
            "pads": [
                {"pin": "1", "x": 0.0, "y": 10.0, "width": 20.0, "height": 20.0, "shape": "circle",
                 "hole_width": 10.0, "hole_height": 10.0},
                {"pin": "2", "x": 37.0, "y": 14.0, "width": 20.0, "height": 12.0, "shape": "oval",
                 "plated_through": true, "hole_width": 16.0, "hole_height": 6.0}
            ]
        })
    }

    fn project() -> (Project, HashMap<String, ComponentFootprint>) {
        let mut p = Project::new("mech");
        p.board.outline = Some(serde_json::from_value(serde_json::json!({
            "kind": "polygon",
            "vertices": [
                {"point": [100.0, 100.0]}, {"point": [500.0, 100.0], "corner": {"kind": "fillet", "size": 30.0}},
                {"point": [500.0, 400.0]}, {"point": [100.0, 400.0]}
            ]
        })).unwrap());
        let mut top = part(0.0, false);
        top.footprint_ref = "T:MH".into();
        let mut bottom = part(90.0, true);
        bottom.id = "p2".into();
        bottom.refdes = "U2".into();
        bottom.footprint_ref = "T:MH".into();
        bottom.x = 300.0;
        p.board.parts = vec![top, bottom];
        p.library.footprints.insert("T:MH".into(), footprint());
        let library = HashMap::from([(
            "T:MH".to_string(),
            ComponentFootprint::from_record("T:MH", &footprint()).unwrap(),
        )]);
        (p, library)
    }

    fn run(p: &Project, library: &HashMap<String, ComponentFootprint>) -> MechanicalExport {
        export(p, library, None, Options::default()).unwrap()
    }

    #[test]
    fn exports_the_true_profile_holes_and_both_sides() {
        let (p, library) = project();
        let out = run(&p, &library);
        let j = &out.json;
        assert_eq!(j.board.size_mm, [40.0, 30.0]);
        assert_eq!(j.frame.origin_canvas, [100.0, 400.0]);
        assert_eq!(j.board.thickness_source, "default");
        assert!(
            j.board
                .outline
                .iter()
                .any(|e| matches!(e, EdgeJson::Arc { .. })),
            "fillet stays an arc"
        );
        // Two parts x (NPTH + slot), none skipped.
        assert_eq!((j.holes.len(), j.skipped_holes.len()), (4, 0));
        let npth = j
            .holes
            .iter()
            .find(|h| h.kind == "npth" && h.refdes.as_deref() == Some("U1"))
            .unwrap();
        // U1 at canvas (100, 200); its pad 1 centre is (10, 20) in the footprint.
        assert_eq!(npth.center, [1.0, 18.0]);
        assert_eq!(npth.diameter_mm, 1.0);
        let slot = j
            .holes
            .iter()
            .find(|h| h.kind == "pth" && h.refdes.as_deref() == Some("U1"))
            .unwrap();
        assert_eq!(
            (slot.slot_length_mm, slot.slot_angle_deg),
            (Some(1.6), Some(0.0))
        );
        // The bottom part's slot turns with it.
        let turned = j
            .holes
            .iter()
            .find(|h| h.kind == "pth" && h.refdes.as_deref() == Some("U2"))
            .unwrap();
        assert_eq!(turned.slot_angle_deg, Some(90.0));
        let (u1, u2) = (&j.parts[0], &j.parts[1]);
        assert_eq!((u1.side, u2.side), ("top", "bottom"));
        assert_eq!(u1.height_source, "unknown");
        let b1 = u1.body_bounds.unwrap();
        assert_eq!((b1[0][2], b1[1][2]), (1.6, 1.6 + PLACEHOLDER_HEIGHT_MM));
        let b2 = u2.body_bounds.unwrap();
        assert_eq!((b2[0][2], b2[1][2]), (-PLACEHOLDER_HEIGHT_MM, 0.0));
        // Footprint origin (2 mm from the left) is where the part frame sits.
        assert_eq!(u1.origin, [2.0, 18.0]);
        assert_eq!(u2.z_axis, [0.0, 0.0, -1.0]);
        assert!(out.step.contains("CYLINDRICAL_SURFACE"));
        assert!(out
            .step
            .contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE('U2','U2'"));
    }

    #[test]
    fn output_is_deterministic_and_the_fingerprint_tracks_mechanics_only() {
        let (mut p, library) = project();
        let first = run(&p, &library);
        assert_eq!(first.step, run(&p, &library).step);
        assert_eq!(first.json.step_sha256.len(), 64);
        // Copper does not change the mechanical fingerprint …
        p.board.traces.push(serde_json::from_value(serde_json::json!({
            "id": "t1", "layer": "front_copper", "x1": 150.0, "y1": 150.0, "x2": 200.0, "y2": 150.0, "width": 2.0
        })).unwrap());
        assert_eq!(
            run(&p, &library).json.mechanical_fingerprint,
            first.json.mechanical_fingerprint
        );
        // … moving a part does.
        p.board.parts[0].x += 10.0;
        assert_ne!(
            run(&p, &library).json.mechanical_fingerprint,
            first.json.mechanical_fingerprint
        );
    }

    #[test]
    fn holes_that_cannot_be_cut_are_reported_not_dropped() {
        let (mut p, library) = project();
        // U1's NPTH now straddles the left edge; U2 overlaps U1.
        p.board.parts[0].x = 95.0;
        p.board.parts[1].x = 95.0;
        p.board.parts[1].flipped = false;
        p.board.parts[1].rotation = 0.0;
        let j = run(&p, &library).json;
        assert_eq!(j.holes.len() + j.skipped_holes.len(), 4);
        assert!(j
            .skipped_holes
            .iter()
            .any(|s| s.reason == "hole reaches the board edge"));
        assert!(j
            .skipped_holes
            .iter()
            .any(|s| s.reason.starts_with("duplicate of")));
    }

    #[test]
    fn a_board_without_outline_is_refused() {
        let (mut p, library) = project();
        p.board.outline = None;
        assert!(export(&p, &library, None, Options::default())
            .unwrap_err()
            .contains("no outline"));
    }

    #[test]
    fn legacy_segments_with_a_cutout_become_two_loops() {
        let (mut p, library) = project();
        p.board.outline = None;
        p.board.parts.clear();
        let seg = |id: &str, a: [f64; 2], b: [f64; 2]| -> core_rs::BoardTrace {
            serde_json::from_value(serde_json::json!({
                "id": id, "layer": "board_outline", "x1": a[0], "y1": a[1], "x2": b[0], "y2": b[1], "width": 1.0
            })).unwrap()
        };
        let square = |n: &str, lo: f64, hi: f64| {
            vec![
                seg(&format!("{n}1"), [lo, lo], [hi, lo]),
                seg(&format!("{n}2"), [hi, hi], [hi, lo]),
                seg(&format!("{n}3"), [hi, hi], [lo, hi]),
                seg(&format!("{n}4"), [lo, hi], [lo, lo]),
            ]
        };
        p.board.traces = square("o", 0.0, 400.0);
        p.board.traces.extend(square("i", 100.0, 200.0));
        let j = run(&p, &library).json;
        assert_eq!(j.board.outline_source, "legacy_segments");
        assert_eq!((j.board.outline.len(), j.board.cutouts.len()), (4, 1));
        p.board.traces.pop();
        assert!(export(&p, &library, None, Options::default())
            .unwrap_err()
            .contains("not closed"));
    }

    #[test]
    fn capsules_measure_gaps() {
        let round = |x: f64| Capsule {
            a: [x, 0.0],
            b: [x, 0.0],
            r: 0.5,
        };
        assert!((round(0.0).gap(&round(2.0)) - 1.0).abs() < 1e-12);
        let slot = Capsule {
            a: [0.0, 0.0],
            b: [2.0, 0.0],
            r: 0.5,
        };
        assert!((slot.gap(&round(3.5)) - 0.5).abs() < 1e-12);
        assert!(slot.gap(&round(1.0)) < 0.0);
    }

    #[test]
    fn rounded_board_keeps_corner_mounting_holes_and_emits_parametric_parts() {
        let mut p = Project::new("rounded");
        // 58 x 70 mm board with 5 mm fillet corners (same geometry as magsafe-pocket-debugger)
        p.board.outline = Some(core_rs::BoardOutline::rectangle(
            100.0,
            100.0,
            580.0,
            700.0,
            core_rs::OutlineCorner::Fillet { size: 50.0 },
        ));
        let mh_rec = serde_json::json!({
            "ref": "MountingHole:MountingHole_2.2mm_M2",
            "units": "canvas", "width": 44.0, "height": 44.0, "origin": [22.0, 22.0],
            "body": {"x": 0.0, "y": 0.0, "width": 44.0, "height": 44.0},
            "pads": [{"pin": "1", "x": 11.0, "y": 11.0, "width": 22.0, "height": 22.0, "shape": "circle",
                      "plated_through": true, "hole_diameter": 22.0, "hole_width": 22.0, "hole_height": 22.0}]
        });
        let r_rec = serde_json::json!({
            "ref": "Resistor_SMD:R_0603_1608Metric",
            "units": "canvas", "width": 30.0, "height": 14.0, "origin": [15.0, 7.0],
            "body": {"x": 0.0, "y": 0.0, "width": 30.0, "height": 14.0},
            "pads": [
                {"pin": "1", "x": 2.0, "y": 2.0, "width": 9.0, "height": 10.0, "shape": "rect"},
                {"pin": "2", "x": 19.0, "y": 2.0, "width": 9.0, "height": 10.0, "shape": "rect"}
            ]
        });
        let library = HashMap::from([
            (
                "MountingHole:MountingHole_2.2mm_M2".to_string(),
                ComponentFootprint::from_record("MountingHole:MountingHole_2.2mm_M2", &mh_rec).unwrap(),
            ),
            (
                "Resistor_SMD:R_0603_1608Metric".to_string(),
                ComponentFootprint::from_record("Resistor_SMD:R_0603_1608Metric", &r_rec).unwrap(),
            ),
        ]);
        // Corner M2 mounting hole centered at canvas (155, 155) -> mechanical (5.5, 64.5)
        let mut h1 = part(0.0, false);
        h1.id = "h1".into();
        h1.refdes = "H1".into();
        h1.footprint_ref = "MountingHole:MountingHole_2.2mm_M2".into();
        h1.x = 133.0;
        h1.y = 133.0;
        let mut r1 = part(0.0, false);
        r1.id = "r1".into();
        r1.refdes = "R1".into();
        r1.footprint_ref = "Resistor_SMD:R_0603_1608Metric".into();
        r1.x = 300.0;
        r1.y = 300.0;
        p.board.parts = vec![h1, r1];

        let out = export(&p, &library, None, Options::default()).unwrap();
        let j = &out.json;
        assert_eq!(j.holes.len(), 1, "corner M2 hole must be cut, not skipped");
        assert_eq!(j.skipped_holes.len(), 0, "skipped: {:?}", j.skipped_holes);
        assert_eq!(j.summary.parts_without_body, 1);
        assert_eq!(j.summary.parts_as_parametric, 1);
        assert_eq!(j.summary.parts_as_placeholder_box, 0);
        let mh = j.parts.iter().find(|q| q.refdes == "H1").unwrap();
        assert_eq!((mh.geometry, mh.height_source), ("none", "none"));
        let r = j.parts.iter().find(|q| q.refdes == "R1").unwrap();
        assert_eq!((r.geometry, r.height_source, r.parametric_family), ("parametric", "parametric", Some("smd_resistor")));
        assert!((r.height_mm.unwrap() - 0.45).abs() < 1e-6);
    }
}

#[cfg(test)]
mod height_check_tests {
    use super::*;

    /// A 2 x 1 x 2 mm block standing on its origin, as a model file.
    fn block() -> Vec<u8> {
        let mut w = StepWriter::new();
        let solid = w.prism(
            "block",
            &Loop2::rect([-1.0, -0.5], [1.0, 0.5]),
            &[],
            0.0,
            2.0,
        );
        let p = w.solid_product("block", "block", &[solid]);
        let identity = Placement {
            origin: [0.0; 3],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
        };
        w.assembly("block-asm", "block-asm", &[(p, identity, "block".into())]);
        w.finish("block.step", "test").into_bytes()
    }

    struct Fake;
    impl ModelLibrary for Fake {
        fn footprint_model(&self, footprint_ref: &str) -> Option<ModelRef> {
            (footprint_ref == "T:TALL").then(|| ModelRef {
                id: "block".into(),
                offset: [0.0; 3],
                scale: [1.0; 3],
                rotate: [0.0; 3],
            })
        }
        fn source_model(&self, _: &str) -> Option<String> {
            None
        }
        fn read(&self, id: &str) -> Option<Vec<u8>> {
            (id == "block").then(block)
        }
        fn contribution(&self, name: &str, _: &str) -> Option<Contribution> {
            (name == "T:DECL").then(|| Contribution {
                id: "decl".into(),
                revision: 1,
                review_status: "unreviewed".into(),
                pads: Vec::new(),
                model: None,
                declared_height_mm: Some(1.8),
            })
        }
    }

    #[test]
    fn height_limits_flag_tall_parts_and_unknown_heights() {
        set_shared_model_library(Box::new(Fake));
        let record = |r: &str| {
            serde_json::json!({
                "ref": r, "units": "canvas", "width": 20.0, "height": 10.0,
                "body": {"x": 0.0, "y": 0.0, "width": 20.0, "height": 10.0},
                "pads": [{"pin": "1", "x": 0.0, "y": 0.0, "width": 5.0, "height": 10.0}]
            })
        };
        let library: HashMap<String, ComponentFootprint> = ["T:TALL", "T:PLAIN", "T:DECL"]
            .into_iter()
            .map(|r| {
                (
                    r.to_string(),
                    ComponentFootprint::from_record(r, &record(r)).unwrap(),
                )
            })
            .collect();
        let mut p = Project::new("height");
        for (id, fp, x) in [
            ("a", "T:TALL", 100.0),
            ("b", "T:PLAIN", 200.0),
            ("c", "T:TALL", 400.0),
            ("d", "T:DECL", 250.0),
        ] {
            p.board.parts.push(
                serde_json::from_value(serde_json::json!({
                    "id": id, "component_id": id, "refdes": id.to_uppercase(), "footprint_ref": fp,
                    "x": x, "y": 100.0, "layer": "front"
                }))
                .unwrap(),
            );
        }
        // Covers A and B, not C.
        let zone = |max: f64| core_rs::BoardKeepout {
            id: "lid".into(),
            outline: vec![[50.0, 50.0], [300.0, 50.0], [300.0, 200.0], [50.0, 200.0]],
            layers: vec!["front_copper".into()],
            forbid_parts: false,
            forbid_traces: false,
            forbid_vias: false,
            forbid_pours: false,
            max_component_height_mm: Some(max),
            reason: Some("lid".into()),
        };
        let codes = |p: &Project| {
            crate::common::drc::design_intent_drc(p, &library)
                .into_iter()
                .map(|i| (i.code, i.location.and_then(|l| l.part_id)))
                .collect::<Vec<_>>()
        };
        assert!(codes(&p).is_empty(), "no height limit, no height check");
        p.board.keepouts = vec![zone(1.5)];
        assert_eq!(
            codes(&p),
            vec![
                ("BOARD_COMPONENT_HEIGHT".to_string(), Some("a".to_string())),
                (
                    "BOARD_COMPONENT_HEIGHT_UNVERIFIED".to_string(),
                    Some("b".to_string())
                ),
                // A shared datasheet height counts as known.
                ("BOARD_COMPONENT_HEIGHT".to_string(), Some("d".to_string())),
            ]
        );
        p.board.keepouts = vec![zone(2.0)];
        assert_eq!(
            codes(&p),
            vec![(
                "BOARD_COMPONENT_HEIGHT_UNVERIFIED".to_string(),
                Some("b".to_string())
            )]
        );
    }
}

#[cfg(test)]
mod contribution_tests {
    use super::*;
    use crate::board::land_pattern::{fingerprint, CanonicalPad};

    /// A 2 x 1 x 2 mm block (long along X) standing on its origin.
    fn block() -> Vec<u8> {
        let mut w = StepWriter::new();
        let solid = w.prism(
            "block",
            &Loop2::rect([-1.0, -0.5], [1.0, 0.5]),
            &[],
            0.0,
            2.0,
        );
        let p = w.solid_product("block", "block", &[solid]);
        let identity = Placement {
            origin: [0.0; 3],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
        };
        w.assembly("asm", "asm", &[(p, identity, "block".into())]);
        w.finish("block.step", "test").into_bytes()
    }

    fn sot() -> Vec<CanonicalPad> {
        [("1", -0.95, -1.1), ("2", 0.95, -1.1), ("3", 0.0, 1.1)]
            .into_iter()
            .map(|(pin, x, y)| CanonicalPad {
                pin: pin.into(),
                x,
                y,
                w: 0.6,
                h: 0.7,
                hole: None,
            })
            .collect()
    }

    struct Shared;
    impl ModelLibrary for Shared {
        fn footprint_model(&self, _: &str) -> Option<ModelRef> {
            None
        }
        fn source_model(&self, _: &str) -> Option<String> {
            None
        }
        fn read(&self, id: &str) -> Option<Vec<u8>> {
            (id == "block").then(block)
        }
        fn contribution(&self, name: &str, fp: &str) -> Option<Contribution> {
            let model = ModelRef {
                id: "block".into(),
                offset: [0.0; 3],
                scale: [1.0; 3],
                rotate: [0.0; 3],
            };
            match name {
                "Lib:SOT" if fp == fingerprint(&sot()) => Some(Contribution {
                    id: "sot".into(),
                    revision: 2,
                    review_status: "unreviewed".into(),
                    pads: sot(),
                    model: Some(model),
                    declared_height_mm: None,
                }),
                "Lib:SOT_TALL" if fp == fingerprint(&sot()) => Some(Contribution {
                    id: "tall".into(),
                    revision: 1,
                    review_status: "unreviewed".into(),
                    pads: sot(),
                    model: Some(model),
                    declared_height_mm: Some(2.5),
                }),
                _ => None,
            }
        }
    }

    /// A stored footprint whose pads are `sot()` turned by `degrees` (CCW,
    /// Y up) after mirroring Y when `mirror`, as an import bakes them.
    fn record(
        r: &str,
        name: Option<&str>,
        degrees: f64,
        mirror: bool,
        nudge: f64,
    ) -> serde_json::Value {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let quarter = (degrees / 90.0).round() as i64 % 2 != 0;
        let pads: Vec<_> = sot()
            .iter()
            .map(|p| {
                let y = if mirror { -p.y } else { p.y } + nudge;
                let (x, y) = (p.x * cos - y * sin, p.x * sin + y * cos);
                let (w, h) = if quarter { (p.h * 10.0, p.w * 10.0) } else { (p.w * 10.0, p.h * 10.0) };
                // Canvas: Y down, about the origin at (50, 50).
                serde_json::json!({"pin": p.pin, "x": 50.0 + x * 10.0 - w / 2.0, "y": 50.0 - y * 10.0 - h / 2.0, "width": w, "height": h})
            })
            .collect();
        let mut v = serde_json::json!({
            "ref": r, "units": "canvas", "width": 100.0, "height": 100.0, "origin": [50.0, 50.0],
            "body": {"x": 40.0, "y": 40.0, "width": 20.0, "height": 20.0}, "pads": pads
        });
        if let Some(n) = name {
            v["source_footprint"] = serde_json::json!(n);
        }
        v
    }

    fn board(
        parts: &[(&str, &str, &str)],
        records: &[serde_json::Value],
    ) -> (Project, HashMap<String, ComponentFootprint>) {
        let library = records
            .iter()
            .map(|r| {
                let key = r["ref"].as_str().unwrap().to_string();
                let entry = ComponentFootprint::from_record(&key, r).unwrap();
                (key, entry)
            })
            .collect();
        let mut p = Project::new("shared");
        p.board.outline = Some(core_rs::BoardOutline::rectangle(
            0.0,
            0.0,
            1000.0,
            1000.0,
            Default::default(),
        ));
        for (i, (id, fp, layer)) in parts.iter().enumerate() {
            p.board.parts.push(
                serde_json::from_value(serde_json::json!({
                    "id": id, "component_id": id, "refdes": id.to_uppercase(), "footprint_ref": fp,
                    "x": 100.0 + 200.0 * i as f64, "y": 400.0, "layer": layer
                }))
                .unwrap(),
            );
        }
        (p, library)
    }

    fn extent(part: &PartJson) -> [f64; 3] {
        let b = part.body_bounds.unwrap();
        [0, 1, 2].map(|k| ((b[1][k] - b[0][k]) * 1000.0).round() / 1000.0)
    }

    #[test]
    fn a_shared_model_lands_on_library_turned_and_mirrored_footprints() {
        let (p, library) = board(
            &[
                ("a", "Lib:SOT", "front"),
                ("b", "KiCad:ki-2", "front"),
                ("c", "KiCad:ki-3", "back"),
                ("d", "KiCad:ki-4", "front"),
                ("e", "KiCad:ki-5", "front"),
            ],
            &[
                record("Lib:SOT", None, 0.0, false, 0.0),
                record("KiCad:ki-2", Some("Lib:SOT"), 90.0, false, 0.0),
                record("KiCad:ki-3", Some("Lib:SOT"), 0.0, true, 0.0),
                // Same name, different land pattern: not this model.
                record("KiCad:ki-4", Some("Lib:SOT"), 0.0, false, 0.3),
                // Same pattern, name never recorded: not matched.
                record("KiCad:ki-5", None, 0.0, false, 0.0),
            ],
        );
        let out = export(&p, &library, Some(&Shared), Options::default())
            .unwrap()
            .json;
        let by = |id: &str| out.parts.iter().find(|q| q.part_id == id).unwrap();
        let a = by("a");
        assert_eq!(
            (a.geometry, a.model_source, a.height_source),
            ("model", Some("contributed"), "model")
        );
        assert_eq!(a.contribution.as_ref().unwrap().revision, 2);
        assert_eq!(extent(a), [2.0, 1.0, 2.0]);
        assert_eq!(a.height_mm, Some(2.0));
        // The import was baked a quarter turn: the model turns with it.
        assert_eq!(extent(by("b")), [1.0, 2.0, 2.0]);
        // The back import is mirrored: the model hangs below the board.
        let c = by("c");
        assert_eq!(c.side, "bottom");
        assert_eq!(c.height_mm, Some(2.0));
        assert!(c.body_bounds.unwrap()[1][2] <= 1e-9, "{:?}", c.body_bounds);
        for id in ["d", "e"] {
            let q = by(id);
            assert_eq!(
                (q.geometry, q.model_source, q.height_source),
                ("box", None, "unknown"),
                "{id}"
            );
            assert!(q.contribution.is_none());
        }
    }

    #[test]
    fn a_named_import_gets_its_library_footprints_bundled_model() {
        struct Pack;
        impl ModelLibrary for Pack {
            fn footprint_model(&self, r: &str) -> Option<ModelRef> {
                (r == "Pkg:SOT").then(|| ModelRef {
                    id: "block".into(),
                    offset: [0.0; 3],
                    scale: [1.0; 3],
                    rotate: [0.0; 3],
                })
            }
            fn source_model(&self, _: &str) -> Option<String> {
                None
            }
            fn read(&self, id: &str) -> Option<Vec<u8>> {
                (id == "block").then(block)
            }
        }
        let (p, library) = board(
            &[
                ("a", "KiCad:ki-1", "back"),
                ("b", "KiCad:ki-2", "front"),
                ("c", "KiCad:ki-3", "front"),
            ],
            &[
                record("Pkg:SOT", None, 0.0, false, 0.0),
                record("KiCad:ki-1", Some("Pkg:SOT"), 270.0, true, 0.0),
                // Named after it, but the pads differ: no model.
                record("KiCad:ki-2", Some("Pkg:SOT"), 0.0, false, 0.2),
                record("KiCad:ki-3", None, 0.0, false, 0.0),
            ],
        );
        let out = export(&p, &library, Some(&Pack), Options::default())
            .unwrap()
            .json;
        let a = &out.parts[0];
        assert_eq!(
            (a.geometry, a.model_source, a.side),
            ("model", None, "bottom")
        );
        assert!(a.model_id.is_some());
        assert_eq!(extent(a), [1.0, 2.0, 2.0]);
        assert!(a.body_bounds.unwrap()[1][2] <= 1e-9);
        for q in &out.parts[1..] {
            assert_eq!(q.geometry, "box", "{}", q.refdes);
        }
    }

    #[test]
    fn a_declared_height_above_the_model_wins() {
        let (p, library) = board(
            &[("a", "Lib:SOT_TALL", "front")],
            &[record("Lib:SOT_TALL", None, 0.0, false, 0.0)],
        );
        let out = export(&p, &library, Some(&Shared), Options::default())
            .unwrap()
            .json;
        let a = &out.parts[0];
        assert_eq!(
            (a.geometry, a.height_source, a.height_mm),
            ("model", "declared", Some(2.5))
        );
        assert!(a.notes.iter().any(|n| n.contains("declared height 2.5")));
    }

    #[test]
    fn exports_without_contributions_keep_their_bytes() {
        // No contribution fields are written when nothing was contributed
        // (bundled models included), so existing fingerprints do not move.
        let (p, library) = board(
            &[("a", "Lib:NONE", "front")],
            &[record("Lib:NONE", None, 0.0, false, 0.0)],
        );
        let out = export(&p, &library, Some(&Shared), Options::default())
            .unwrap()
            .json;
        let text = serde_json::to_string(&out.parts).unwrap();
        assert!(
            !text.contains("model_source") && !text.contains("contribution"),
            "{text}"
        );
    }

    #[test]
    fn contributed_model_beats_local_official_model() {
        struct DesktopWithOfficial;
        impl ModelLibrary for DesktopWithOfficial {
            fn footprint_model(&self, _: &str) -> Option<ModelRef> {
                None
            }
            fn source_model(&self, _: &str) -> Option<String> {
                None
            }
            fn official_footprint_model(&self, r: &str) -> Option<ModelRef> {
                (r == "Lib:SOT" || r == "Lib:OFFICIAL_ONLY").then(|| ModelRef {
                    id: "official".into(),
                    offset: [0.0; 3],
                    scale: [1.0; 3],
                    rotate: [0.0; 3],
                })
            }
            fn read(&self, id: &str) -> Option<Vec<u8>> {
                (id == "block" || id == "official").then(block)
            }
            fn contribution(&self, name: &str, fp: &str) -> Option<Contribution> {
                (name == "Lib:SOT" && fp == fingerprint(&sot())).then(|| Contribution {
                    id: "user-sot".into(),
                    revision: 1,
                    review_status: "local".into(),
                    pads: sot(),
                    model: Some(ModelRef {
                        id: "block".into(),
                        offset: [0.0; 3],
                        scale: [1.0; 3],
                        rotate: [0.0; 3],
                    }),
                    declared_height_mm: None,
                })
            }
        }
        let (p, library) = board(
            &[("a", "Lib:SOT", "front"), ("b", "Lib:OFFICIAL_ONLY", "front")],
            &[
                record("Lib:SOT", None, 0.0, false, 0.0),
                record("Lib:OFFICIAL_ONLY", None, 0.0, false, 0.0),
            ],
        );
        let out = export(&p, &library, Some(&DesktopWithOfficial), Options::default())
            .unwrap()
            .json;
        let a = out.parts.iter().find(|q| q.part_id == "a").unwrap();
        assert_eq!(a.model_id.as_deref(), Some("block"));
        assert_eq!(a.model_source, Some("contributed"));
        let b = out.parts.iter().find(|q| q.part_id == "b").unwrap();
        assert_eq!(b.model_id.as_deref(), Some("official"));
        assert_eq!(b.model_source, None);
    }
}
