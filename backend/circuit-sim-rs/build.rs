//! The engine build id: a hash of the sources, so a stale WebAssembly file
//! is refused (frontend/web/scripts/wasm-build-id.mjs computes the same).
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn hash_sources(dir: &Path, hash: &mut Sha256) {
    let mut paths = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect::<Vec<_>>();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            hash_sources(&p, hash);
        } else {
            println!("cargo:rerun-if-changed={}", p.display());
            // Native APIs and browser WASM may be built on different operating systems.
            hash.update(p.to_string_lossy().replace('\\', "/").as_bytes());
            hash.update(fs::read(p).unwrap());
        }
    }
}

fn main() {
    let mut hash = Sha256::new();
    hash_sources(Path::new("src"), &mut hash);
    for path in ["Cargo.toml", "build.rs", "../Cargo.toml", "../Cargo.lock"] {
        println!("cargo:rerun-if-changed={path}");
        hash.update(fs::read(path).unwrap());
    }
    println!("cargo:rustc-env=CIRCUIT_SIM_BUILD={:x}", hash.finalize());
}
