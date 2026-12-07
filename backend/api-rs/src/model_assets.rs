//! Portable, content-addressed STEP assets. KiCad files are read only by the
//! offline pack builder; serving a pack never consults a host KiCad install.
use crate::common::footprint::parse_footprint_model_3d;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Model {
    pub model_id: String,
    pub format: String,
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    pub rotate: [f64; 3],
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    source: String,
    revision: String,
    license: String,
    footprints: BTreeMap<String, Model>,
    /// Original package-relative model path (without extension) -> asset ID.
    models: BTreeMap<String, String>,
    unavailable: Vec<String>,
}

pub(crate) struct ModelAssets {
    root: PathBuf,
    manifest: Manifest,
    ids: BTreeSet<String>,
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl ModelAssets {
    pub fn load(root: &Path) -> Result<Self, String> {
        let manifest: Manifest = serde_json::from_slice(
            &fs::read(root.join("manifest.json")).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        if manifest.version != 1 {
            return Err("Unsupported model manifest version".into());
        }
        let mut ids = BTreeSet::new();
        for model in manifest.footprints.values() {
            if !valid_id(&model.model_id)
                || model.format != "step"
                || !model
                    .offset
                    .iter()
                    .chain(&model.scale)
                    .chain(&model.rotate)
                    .all(|v| v.is_finite())
            {
                return Err("Invalid model metadata".into());
            }
            ids.insert(model.model_id.clone());
        }
        if manifest.models.values().any(|id| !ids.contains(id)) {
            return Err("Unknown source model ID".into());
        }
        for id in &ids {
            if !root.join("models").join(format!("{id}.step")).is_file() {
                return Err(format!("Missing model {id}"));
            }
        }
        Ok(Self {
            root: root.to_owned(),
            manifest,
            ids,
        })
    }

    pub(crate) fn catalog(&self) -> Vec<serde_json::Value> {
        let names: BTreeMap<_, _> = self.manifest.models.iter().map(|(name, id)| (id, name)).collect();
        self.manifest.footprints.iter().map(|(footprint, model)| {
            let name = names.get(&model.model_id).map_or(footprint.as_str(), |s| s.as_str());
            serde_json::json!({"footprint": footprint, "path": format!("{name}.step"),
                "asset": model.model_id, "origin": "同梱モデルパック", "license": self.manifest.license,
                "attribution": self.manifest.source})
        }).collect()
    }

    pub fn footprint(&self, reference: &str) -> Option<&Model> {
        self.manifest.footprints.get(reference)
    }

    pub fn source_model(&self, path: &str) -> Option<&str> {
        let relative = path
            .split_once('}')
            .map(|(_, rest)| rest.trim_start_matches('/'))
            .unwrap_or(path);
        let key = Path::new(relative)
            .with_extension("")
            .to_string_lossy()
            .into_owned();
        self.manifest.models.get(&key).map(String::as_str)
    }

    pub fn read(&self, id: &str) -> Option<Vec<u8>> {
        if !self.ids.contains(id) {
            return None;
        }
        let bytes = fs::read(self.root.join("models").join(format!("{id}.step"))).ok()?;
        // Immutable URLs must never serve different bytes after a corrupt copy.
        (crate::project_archive::hash(&bytes) == id).then_some(bytes)
    }
}

pub(crate) fn build(source: &Path, output: &Path, revision: &str) -> Result<(), String> {
    let run = || -> Result<(), Box<dyn std::error::Error>> {
        // A failed build leaves an incomplete directory, never a valid manifest.
        fs::create_dir(output)?;
        fs::create_dir(output.join("models"))?;
        let models_root = fs::canonicalize(source.join("3dmodels"))?;
        let mut manifest = Manifest {
            version: 1,
            source: "https://www.kicad.org/libraries/download/".into(),
            revision: revision.into(),
            license: "CC-BY-SA-4.0 with KiCad libraries exception; see licenses/".into(),
            footprints: BTreeMap::new(),
            models: BTreeMap::new(),
            unavailable: Vec::new(),
        };
        let mut files = Vec::new();
        for library in fs::read_dir(source.join("footprints"))? {
            let library = library?.path();
            if library.extension().and_then(|v| v.to_str()) != Some("pretty") {
                continue;
            }
            for file in fs::read_dir(&library)? {
                let file = file?.path();
                if file.extension().and_then(|v| v.to_str()) == Some("kicad_mod") {
                    files.push(file);
                }
            }
        }
        files.sort();
        for file in files {
            let reference = format!(
                "{}:{}",
                file.parent()
                    .unwrap()
                    .file_stem()
                    .unwrap()
                    .to_string_lossy(),
                file.file_stem().unwrap().to_string_lossy()
            );
            let text = fs::read_to_string(&file)?;
            let Some(model) = parse_footprint_model_3d(&text, &source.to_string_lossy()) else {
                manifest.unavailable.push(reference);
                continue;
            };
            if !matches!(model.format.as_str(), "step" | "stp") {
                manifest.unavailable.push(reference);
                continue;
            }
            let path = fs::canonicalize(&model.path)?;
            let relative = path.strip_prefix(&models_root)?;
            let bytes = fs::read(&path)?;
            let id = crate::project_archive::hash(&bytes);
            let destination = output.join("models").join(format!("{id}.step"));
            if !destination.exists() {
                fs::write(destination, bytes)?;
            }
            manifest.models.insert(
                relative.with_extension("").to_string_lossy().into_owned(),
                id.clone(),
            );
            manifest.footprints.insert(
                reference,
                Model {
                    model_id: id,
                    format: "step".into(),
                    offset: model.offset,
                    scale: model.scale,
                    rotate: model.rotate,
                },
            );
        }
        if manifest.footprints.is_empty() {
            return Err("No usable STEP models found".into());
        }
        fs::write(
            output.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest)?,
        )?;
        println!(
            "Model assets: {} footprints, {} source models, {} unavailable",
            manifest.footprints.len(),
            manifest.models.len(),
            manifest.unavailable.len()
        );
        Ok(())
    };
    run().map_err(|e| e.to_string())
}

