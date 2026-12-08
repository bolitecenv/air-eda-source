//! The solver build id: a hash of the sources. EMC cache keys include it, so
//! a changed solver never reuses an older solver's fields.
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn hash_sources(root: &Path, dir: &Path, hash: &mut Sha256) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut paths = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            hash_sources(root, &p, hash);
        } else {
            println!("cargo:rerun-if-changed={}", p.display());
            hash.update(
                p.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
                    .as_bytes(),
            );
            hash.update(fs::read(p).unwrap());
        }
    }
}

pub fn emit(source_crate: &Path) {
    let mut hash = Sha256::new();
    hash_sources(source_crate, &source_crate.join("src"), &mut hash);
    let algorithm = source_crate.join("fingerprint.rs");
    println!("cargo:rerun-if-changed={}", algorithm.display());
    hash.update(fs::read(algorithm).unwrap());
    for file in ["build.rs", "Cargo.toml", "../Cargo.toml", "../Cargo.lock"] {
        println!("cargo:rerun-if-changed={file}");
        hash.update(fs::read(file).unwrap());
    }
    println!("cargo:rustc-env=EMC_FDTD_BUILD={:x}", hash.finalize());
}
