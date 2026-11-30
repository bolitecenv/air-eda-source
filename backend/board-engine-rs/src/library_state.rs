//! Stored library geometry and its disk-to-domain conversion.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;

/// Paths shared by the library loader, API writers, and offline generator.
/// Components and footprint geometry have separate catalogs under this root.
#[derive(Clone, Debug)]
pub struct LibraryPaths {
    pub root: std::path::PathBuf,
}

impl LibraryPaths {
    pub fn new(root: std::path::PathBuf) -> Self {
        Self { root }
    }

    pub fn ensure_dirs(&self) -> std::io::Result<()> {
        fs::create_dir_all(self.root.join("components"))?;
        fs::create_dir_all(self.root.join("footprints"))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ComponentFootprint {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub supplier: String,
    #[serde(default)]
    pub supplier_part_number: String,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub mpn: Option<String>,
    #[serde(default)]
    pub symbol_ref: Option<String>,
    pub footprint_ref: Option<String>,
    #[serde(default)]
    pub model_3d_ref: Option<String>,
    pub footprint_model: Option<FootprintModel>,
    #[serde(default)]
    pub pins: Vec<serde_json::Value>,
    #[serde(default)]
    pub added_at: String,
    /// Where the source footprint's own origin lies in the stored geometry
    /// (canvas units): 3D models are authored around it. Derived from the
    /// stored record on load; never serialised.
    #[serde(skip)]
    pub origin: Option<[f64; 2]>,
    /// An imported footprint's original 3D model reference, as stored.
    #[serde(skip)]
    pub model_3d: Option<serde_json::Value>,
    /// The library name ("Library:Name") an imported footprint was placed
    /// from, when the import recorded it. Shared 3D models are keyed by it.
    #[serde(skip)]
    pub source_footprint: Option<String>,
}

impl ComponentFootprint {
    /// The library entry for a stored footprint record, with the geometry
    /// the checks use and the origin and model reference 3D export uses.
    pub fn from_record(footprint_ref: &str, record: &serde_json::Value) -> Option<Self> {
        let model = footprint_model_from_json(record)?;
        let origin = record["origin"]
            .as_array()
            .and_then(|o| Some([o.first()?.as_f64()?, o.get(1)?.as_f64()?]))
            .filter(|o| o.iter().all(|v| v.is_finite()));
        let model_3d = record
            .get("model_3d")
            .filter(|m| m["source_path"].as_str().is_some_and(|p| !p.is_empty()))
            .cloned();
        let source_footprint = record["source_footprint"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Some(ComponentFootprint {
            footprint_ref: Some(footprint_ref.to_string()),
            footprint_model: Some(model),
            origin,
            model_3d,
            source_footprint,
            ..Default::default()
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FootprintModel {
    // f64 throughout: these are written from the KiCad parser's f64 geometry by
    // `build-library`, and f32 was quietly rounding pad positions (395.4 became
    // 395.4000015) so the library could not reproduce the geometry exactly.
    pub width: f64,
    pub height: f64,
    pub body: FootprintBody,
    pub pads: Vec<FootprintPad>,
    #[serde(default)]
    pub silk: Vec<crate::common::footprint::KicadSilkDto>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FootprintBody {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub round: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FootprintPad {
    pub pin: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub round: Option<bool>,
    pub shape: Option<String>,
    pub angle: Option<f64>,
    pub roundrect_rratio: Option<f64>,
    pub plated_through: Option<bool>,
    pub hole_diameter: Option<f64>,
    pub hole_shape: Option<String>,
    pub hole_width: Option<f64>,
    pub hole_height: Option<f64>,
    /// SMD copper on the outer layer opposite the footprint's own side (a
    /// two-sided card-edge connector's bottom fingers). Absent: same side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opposite_side: Option<bool>,
}

/// Load canvas-unit geometry from the footprint catalog for routing, checks,
/// rendering, and export. Legacy non-canvas records are skipped; no live KiCad
/// lookup substitutes different geometry for what the library actually stores.
pub fn load_footprint_library(
    footprints_dir: &std::path::Path,
) -> (
    HashMap<String, ComponentFootprint>,
    BTreeMap<String, serde_json::Value>,
) {
    let mut map = HashMap::new();
    let mut geometry = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(footprints_dir) else {
        return (map, geometry);
    };

    let mut stale = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        if path.file_stem().and_then(|s| s.to_str()) == Some("index") {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(footprint) = serde_json::from_str::<serde_json::Value>(&content) else {
            continue;
        };
        let Some(footprint_ref) = footprint["ref"]
            .as_str()
            .or_else(|| footprint["name"].as_str())
            .map(str::to_string)
        else {
            continue;
        };

        // Geometry written before `build-library` existed carried pad sizes in
        // millimetres with every pad at the origin. Reading it as canvas units
        // would stack every pad of the part on one spot, so it is skipped: a
        // footprint with no geometry is reported as such, which is true, rather
        // than being silently misplaced.
        if footprint["units"].as_str() != Some("canvas") {
            stale += 1;
            continue;
        }

        let Some(entry) = ComponentFootprint::from_record(&footprint_ref, &footprint) else {
            continue;
        };

        geometry.insert(footprint_ref.clone(), footprint.clone());
        map.insert(footprint_ref, entry);
    }

    if stale > 0 {
        tracing::warn!(
            "{stale} footprint(s) have geometry from before `build-library`; \
             re-run `api-rs build-library` to fill them in"
        );
    }
    (map, geometry)
}

/// The stored footprint geometry as the router and the DRC consume it.
/// `None` when there is no copper to place.
pub fn footprint_model_from_json(footprint: &serde_json::Value) -> Option<FootprintModel> {
    let pads: Vec<FootprintPad> = footprint["pads"]
        .as_array()
        .map(|items| items.iter().map(footprint_pad_from_json).collect())
        .unwrap_or_default();
    if pads.is_empty() && footprint["graphic_only"].as_bool() != Some(true) {
        return None;
    }
    let body = &footprint["body"];
    Some(FootprintModel {
        width: footprint["width"].as_f64().unwrap_or(0.0),
        height: footprint["height"].as_f64().unwrap_or(0.0),
        body: FootprintBody {
            x: body["x"].as_f64().unwrap_or(0.0),
            y: body["y"].as_f64().unwrap_or(0.0),
            width: body["width"].as_f64().unwrap_or(0.0),
            height: body["height"].as_f64().unwrap_or(0.0),
            round: None,
        },
        pads,
        silk: serde_json::from_value(footprint["silk"].clone()).unwrap_or_default(),
    })
}

fn footprint_pad_from_json(pad: &serde_json::Value) -> FootprintPad {
    let number = |key: &str| pad[key].as_f64().unwrap_or(0.0);
    FootprintPad {
        // `build-library` writes the parser's own field name.
        pin: pad["pin"]
            .as_str()
            .or_else(|| pad["number"].as_str())
            .unwrap_or("")
            .to_string(),
        x: number("x"),
        y: number("y"),
        width: number("width"),
        height: number("height"),
        round: pad["round"].as_bool(),
        shape: pad["shape"].as_str().map(str::to_string),
        angle: pad.get("angle").and_then(|v| v.as_f64()),
        roundrect_rratio: pad.get("roundrect_rratio").and_then(|v| v.as_f64()),
        plated_through: pad["plated_through"].as_bool(),
        hole_diameter: pad.get("hole_diameter").and_then(|v| v.as_f64()),
        hole_shape: pad["hole_shape"].as_str().map(str::to_string),
        hole_width: pad.get("hole_width").and_then(|v| v.as_f64()),
        hole_height: pad.get("hole_height").and_then(|v| v.as_f64()),
        // Card-edge fingers on the copper opposite the footprint's side.
        opposite_side: pad["opposite_side"].as_bool(),
    }
}
