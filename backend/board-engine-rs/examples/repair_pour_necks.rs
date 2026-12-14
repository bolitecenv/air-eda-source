//! Usage: repair_pour_necks input.json preview.json max_travel_mm via_id ...
//! Automatic: repair_pour_necks input.json preview.json max_travel_mm --auto [length_locked_net ...]
//! Only nominate single-leg escapes that are not length constrained.
use board_engine_rs::{
    auto_router::pours::necks::{plan_neck_repair, plan_neck_slides},
    ComponentFootprint,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let p: core_rs::Project =
        serde_json::from_slice(&std::fs::read(args.next().ok_or("missing input")?)?)?;
    let output = args.next().ok_or("missing output")?;
    let limit = args.next().ok_or("missing travel limit in mm")?.parse()?;
    let lib = p
        .library
        .footprints
        .iter()
        .map(|(k, v)| (k.clone(), ComponentFootprint::from_record(k, v).expect(k)))
        .collect();
    let mut args = args.peekable();
    let result = if args.peek().is_some_and(|s| s == "--auto") {
        args.next();
        plan_neck_repair(&p, &lib, limit, &args.collect())?
    } else {
        plan_neck_slides(&p, &lib, &args.collect(), limit)?
    }
    .ok_or("No complete repair found")?;
    serde_json::to_writer(std::fs::File::create_new(output)?, &result)?;
    Ok(())
}
