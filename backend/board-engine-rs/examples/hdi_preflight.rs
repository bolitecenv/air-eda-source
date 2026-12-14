//! Run local launch trials on independent copies. Outputs contain open
//! diagnostic stubs and must not be used as completed routing.
use board_engine_rs::{
    auto_router::diagnostics::hdi::{compare_rails, evaluate},
    ComponentFootprint,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let base: core_rs::Project =
        serde_json::from_slice(&std::fs::read(args.next().ok_or("base project")?)?)?;
    let dir = std::path::PathBuf::from(args.next().ok_or("output directory")?);
    std::fs::create_dir_all(&dir)?;
    if std::fs::read_dir(&dir)?.next().is_some() {
        return Err("use a fresh output directory to avoid mixing trials".into());
    }
    let lib = base
        .library
        .footprints
        .iter()
        .map(|(k, v)| {
            ComponentFootprint::from_record(k, v)
                .map(|fp| (k.clone(), fp))
                .ok_or_else(|| format!("invalid footprint {k}"))
        })
        .collect::<Result<_, _>>()?;
    for (key, compare, small) in [
        ("A", false, false),
        ("B", true, false),
        ("C", false, true),
        ("D", true, true),
        ("E", true, false),
    ] {
        let mut p = base.clone();
        if compare {
            for z in &mut p.board.zones {
                if z.layer == "in1_copper" && z.net_name.eq_ignore_ascii_case("GND") {
                    z.clearance = 2.
                }
            }
        }
        let (probe, mut result) = if key == "E" {
            compare_rails(&p, &lib)?
        } else {
            evaluate(&p, &lib, small)?
        };
        std::fs::write(
            dir.join(format!("{key}.json")),
            serde_json::to_vec(&result)?,
        )?;
        result.as_object_mut().unwrap().remove("sites");
        println!("{key} {result}");
        if result["verified"] == true {
            std::fs::write(
                dir.join(format!("{key}-probe.json")),
                serde_json::to_vec(&probe)?,
            )?
        }
    }
    Ok(())
}
