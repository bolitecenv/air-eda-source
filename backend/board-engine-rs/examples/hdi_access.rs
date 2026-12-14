//! cargo run --release --example hdi_access -- base.json routed.json
use board_engine_rs::{auto_router::diagnostics::hdi::compare_access, ComponentFootprint};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let p: core_rs::Project =
        serde_json::from_slice(&std::fs::read(args.next().ok_or("base project")?)?)?;
    let live = serde_json::from_slice(&std::fs::read(args.next().ok_or("routed project")?)?)?;
    let lib = p
        .library
        .footprints
        .iter()
        .map(|(k, v)| {
            ComponentFootprint::from_record(k, v)
                .map(|fp| (k.clone(), fp))
                .ok_or_else(|| format!("invalid footprint {k}"))
        })
        .collect::<Result<_, _>>()?;
    println!(
        "{}",
        serde_json::to_string(&compare_access(&p, &live, &lib)?)?
    );
    Ok(())
}
