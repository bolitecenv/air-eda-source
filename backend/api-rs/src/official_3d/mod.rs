//! Only reference metadata is compiled into the app. The client downloads the STEP from KiCad.
use serde_json::{json, Value};
use std::{collections::HashMap, sync::OnceLock};

const REVISION: &str = "d5db5cea003fe2b4b1c9b145f5fcbd5fdb48f8ca";
const REPOSITORY: &str = "https://gitlab.com/kicad/libraries/kicad-packages3D";
type Transforms = [[f64; 3]; 3];
const IDENTITY: Transforms = [[0.; 3], [1.; 3], [0.; 3]];

struct Index {
    models: HashMap<&'static str, (&'static str, u64)>,
    footprints: HashMap<&'static str, (&'static str, Transforms)>,
}
fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut models = HashMap::new();
        for row in include_str!("models.tsv").lines() {
            let mut fields = row.split('\t');
            let sha = fields.next().unwrap();
            let size = fields.next().unwrap().parse().unwrap();
            models.insert(fields.next().unwrap(), (sha, size));
        }
        let mut footprints = HashMap::new();
        for row in include_str!("footprints.tsv").lines() {
            let mut fields = row.split('\t');
            let name = fields.next().unwrap();
            let file = fields.next().unwrap();
            let transforms = fields
                .next()
                .map(|s| serde_json::from_str(s).unwrap())
                .unwrap_or(IDENTITY);
            footprints.insert(name, (file, transforms));
        }
        Index { models, footprints }
    })
}
fn imported_path(raw: &str) -> Option<String> {
    let (variable, file) = raw.split_once("}/")?;
    let var = variable.strip_prefix("${")?;
    if var != "KISYS3DMOD"
        && !var
            .strip_prefix("KICAD")
            .and_then(|s| s.strip_suffix("_3DMODEL_DIR"))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let (base, ext) = file.rsplit_once('.')?;
    match ext.to_ascii_lowercase().as_str() {
        "wrl" => Some(format!("{base}.step")),
        "stp" | "step" => Some(file.to_string()),
        _ => None,
    }
}
pub(crate) fn reference(name: &str, record: &Value) -> Option<Value> {
    if let Some(pin) = record.get("official_3d") {
        // Preserve the exact reference from a shared design, including older revisions.
        return Some(pin.clone());
    }
    let imported = record.get("model_3d").filter(|m| !m.is_null());
    let path;
    let (file, [offset, scale, rotate]) = if let Some(m) = imported {
        path = imported_path(m["source_path"].as_str()?)?;
        let transform = |key: &str, fallback| -> Option<[f64; 3]> {
            match m.get(key) {
                Some(v) => serde_json::from_value(v.clone()).ok(),
                None => Some(fallback),
            }
        };
        (
            path.as_str(),
            [
                transform("offset", IDENTITY[0])?,
                transform("scale", IDENTITY[1])?,
                transform("rotate", IDENTITY[2])?,
            ],
        )
    } else {
        *index().footprints.get(name)?
    };
    let (sha256, size) = index().models.get(file)?;
    Some(
        json!({"repository": REPOSITORY, "commit": REVISION, "path": file, "sha256": sha256, "size": size,
        "offset": offset, "scale": scale, "rotate": rotate,
        "source_rotation": imported.and_then(|m| m["source_rotation"].as_f64()).unwrap_or(0.),
        "source_back": imported.and_then(|m| m["source_back"].as_bool()).unwrap_or(false)}),
    )
}
pub(crate) fn pin(project: &mut core_rs::Project) -> bool {
    let mut changed = false;
    for (name, record) in &mut project.library.footprints {
        if record.get("official_3d").is_none() {
            if let Some(pin) = reference(name, record) {
                record["official_3d"] = pin;
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_explicit_placement_and_pinned_revisions() {
        let name = "Resistor_SMD:R_0603_1608Metric";
        let catalog = reference(name, &json!({})).unwrap();
        assert_eq!(catalog["size"], 40618);
        let mut imported = json!({"model_3d": {
            "source_path": "${KICAD9_3DMODEL_DIR}/Resistor_SMD.3dshapes/R_0603_1608Metric.wrl",
            "offset": [0., 3., 0.], "rotate": [0., 0., 90.], "source_back": true
        }});
        let pin = reference(name, &imported).unwrap();
        assert_eq!(pin["sha256"], catalog["sha256"]);
        assert_eq!(pin["offset"][1], 3.);
        assert_eq!(pin["rotate"][2], 90.);
        assert_eq!(pin["source_back"], true);
        imported["model_3d"]["source_path"] = json!("company/private.step");
        assert!(reference(name, &imported).is_none());
        imported["official_3d"] = pin.clone();
        assert_eq!(reference(name, &imported), Some(pin));
    }
}
