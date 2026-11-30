use sha2::{Digest, Sha256};
use std::{fs, path::Path};
fn tree(base: &Path, dir: &Path, h: &mut Sha256) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut ps = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    ps.sort();
    for p in ps {
        if p.is_dir() {
            tree(base, &p, h)
        } else {
            h.update(
                p.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
                    .as_bytes(),
            );
            h.update(fs::read(p).unwrap());
        }
    }
}
pub fn emit(base: &Path) {
    let mut h = Sha256::new();
    for dir in [
        "board-compute-rs/src",
        "board-engine-rs/src",
        "core-rs/src",
        "route-preview-rs/src",
    ] {
        tree(base, &base.join(dir), &mut h);
    }
    for p in [
        "board-compute-rs/Cargo.toml",
        "board-engine-rs/Cargo.toml",
        "core-rs/Cargo.toml",
        "route-preview-rs/Cargo.toml",
        "board-compute-rs/build.rs",
        "board-compute-rs/fingerprint.rs",
        "Cargo.toml",
        "Cargo.lock",
    ] {
        println!("cargo:rerun-if-changed={}", base.join(p).display());
        h.update(p.as_bytes());
        h.update(fs::read(base.join(p)).unwrap());
    }
    println!("cargo:rustc-env=BOARD_COMPUTE_BUILD={:x}", h.finalize());
}
