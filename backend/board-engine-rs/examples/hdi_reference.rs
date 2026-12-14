//! cargo run --release --example hdi_reference -- base.json routed.json new-directory
use board_engine_rs::{auto_router::diagnostics::hdi::l4_comparison, ComponentFootprint};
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
    let dir = std::path::PathBuf::from(args.next().ok_or("new output directory")?);
    let (base, copy, info) = l4_comparison(&p, &live, &lib)?;
    std::fs::create_dir(&dir)?;
    for (name, project) in [("base.json", base), ("routed.json", copy)] {
        let mut w = std::io::BufWriter::new(std::fs::File::create_new(dir.join(name))?);
        serde_json::to_writer(&mut w, &project)?;
        std::io::Write::flush(&mut w)?;
    }
    println!("{info}");
    Ok(())
}
