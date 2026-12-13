//! Diagnose a routed project (including its existing traces and vias).
use board_engine_rs::{auto_router::diagnostics::diagnose_open, ComponentFootprint};
fn main() {
    let file = std::env::args().nth(1).expect("routed project.json");
    let p: core_rs::Project = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let lib = p
        .library
        .footprints
        .iter()
        .map(|(k, v)| (k.clone(), ComponentFootprint::from_record(k, v).expect(k)))
        .collect();
    let rows = diagnose_open(&p, &lib);
    println!("{}", serde_json::to_string(&rows).unwrap());
}
