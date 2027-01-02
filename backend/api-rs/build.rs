use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    println!("cargo:rerun-if-changed={}", dir.display());
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            collect(&p, files);
        } else if matches!(p.extension().and_then(|s| s.to_str()), Some("rs" | "py")) {
            files.push(p);
        }
    }
}
#[path = "../board-compute-rs/fingerprint.rs"]
mod compute_fingerprint;
#[path = "../api-rs/archive_fingerprint.rs"]
mod archive_fingerprint;
fn main() {
    println!("cargo:rustc-check-cfg=cfg(air_eda_local)");
    println!("cargo:rustc-cfg=air_eda_local");
    archive_fingerprint::emit(Path::new(".."));
    if std::env::var_os("CARGO_FEATURE_LOCAL_WEB").is_some() {
        println!("cargo:rerun-if-changed=../../frontend/web/dist-oss");
    }
    compute_fingerprint::emit(Path::new(".."));
    let mut files = vec![PathBuf::from("../Cargo.lock")];
    collect(Path::new("src"), &mut files);
    collect(Path::new("../core-rs/src"), &mut files);
    collect(Path::new("../board-engine-rs/src"), &mut files);
    collect(Path::new("../route-preview-rs/src"), &mut files);
    collect(Path::new("../emc-fdtd-rs/src"), &mut files);
    collect(Path::new("scripts"), &mut files);
    files.sort_by_key(|p| p.to_string_lossy().replace('\\', "/"));
    let mut hash = Sha256::new();
    for p in files {
        println!("cargo:rerun-if-changed={}", p.display());
        hash.update(p.to_string_lossy().replace('\\', "/").as_bytes());
        hash.update([0]);
        hash.update(fs::read(p).unwrap());
    }
    println!(
        "cargo:rustc-env=AIR_EDA_ANALYSIS_BUILD={:x}",
        hash.finalize()
    );
}
