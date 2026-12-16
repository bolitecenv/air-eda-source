// Both API builds read the same files relative to the public backend.
// A conservative release gate, not a reason to reject older readable archives.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub fn emit(backend: &Path) {
    let mut digest = Sha256::new();
    for file in [
        "api-rs/src/project_archive.rs",
        "api-rs/src/project_versions.rs",
        "core-rs/src/model.rs",
        "core-rs/src/project_info.rs",
        "core-rs/src/fabrication.rs",
        "core-rs/src/stackup.rs",
        "core-rs/src/net_classes.rs",
        "core-rs/src/sim_model.rs",
        "core-rs/src/dc_model.rs",
    ] {
        let path = backend.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        digest.update(file.as_bytes());
        digest.update([0]);
        digest.update(fs::read(path).unwrap());
    }
    println!("cargo:rustc-env=AIR_EDA_PROJECT_ARCHIVE={:x}", digest.finalize());
}
