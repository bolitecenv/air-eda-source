//! cargo run --release --example hdi_close -- base.json routed.json closed.json
use board_engine_rs::{
    auto_router::diagnostics::hdi::{complete, RecoveryStage},
    ComponentFootprint,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let p: core_rs::Project =
        serde_json::from_slice(&std::fs::read(args.next().ok_or("base project")?)?)?;
    let mut live = serde_json::from_slice(&std::fs::read(args.next().ok_or("routed project")?)?)?;
    let path = args.next().ok_or("new output file")?;
    let start = match args.next().as_deref() {
        None => RecoveryStage::Local,
        Some("--extended-only") if args.next().is_none() => RecoveryStage::Extended,
        Some("--transitions-only") if args.next().is_none() => RecoveryStage::Transitions,
        Some("--congestion-only") if args.next().is_none() => RecoveryStage::Congestion,
        Some("--trim-only") if args.next().is_none() => RecoveryStage::Trim,
        _ => {
            return Err(
                "expected [--extended-only|--transitions-only|--congestion-only|--trim-only]"
                    .into(),
            )
        }
    };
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
    complete(
        &p,
        &mut live,
        &lib,
        &board_engine_rs::auto_router::ProgressReporter::new(None, String::new()),
        start,
    )?;
    use std::io::Write;
    let mut out = std::io::BufWriter::new(std::fs::File::create_new(path)?);
    serde_json::to_writer(&mut out, &live)?;
    out.flush()?;
    Ok(())
}
