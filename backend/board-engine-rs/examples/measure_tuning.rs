//! Usage: measure_tuning input.json groups.json output.json [--generate|--dense|--round|--smooth|--bezier]
//! Groups are arrays of signals. Each signal lists its tunable net first,
//! followed by optional fixed series segments (e.g. across a resistor).
use board_engine_rs::{
    auto_router::{match_lengths, net_total_length, reconstruct_lengths},
    ComponentFootprint,
};
use core_rs::Project;
use std::{collections::HashMap, env, fs};
fn main() {
    let a: Vec<_> = env::args().collect();
    let mut p: Project = serde_json::from_slice(&fs::read(&a[1]).unwrap()).unwrap();
    let lib: HashMap<_, _> = p
        .library
        .footprints
        .iter()
        .map(|(k, v)| (k.clone(), ComponentFootprint::from_record(k, v).expect(k)))
        .collect();
    let groups: Vec<Vec<Vec<String>>> = serde_json::from_slice(&fs::read(&a[2]).unwrap()).unwrap();
    let nets: Vec<_> = groups.iter().flatten().map(|n| n[0].clone()).collect();
    let layers = p.board.layer_count;
    let length = |p: &Project, signal: &Vec<String>| {
        signal.iter().map(|n| net_total_length(p, n)).sum::<f64>()
    };
    if a.get(4).is_some_and(|x| x == "--bezier") {
        eprintln!(
            "routed {} nets",
            board_engine_rs::auto_router::route_bezier_lengths(&mut p, &lib, &nets)
        );
    } else if a.get(4).is_some_and(|x| x == "--smooth") {
        let mut selected = nets.clone();
        selected.extend(a.iter().skip(5).cloned());
        eprintln!(
            "smoothed {} nets",
            board_engine_rs::auto_router::smooth_tuned_lengths(&mut p, &lib, &selected)
        );
    } else if a.get(4).is_some_and(|x| x == "--round") {
        eprintln!(
            "rounded {} nets",
            board_engine_rs::auto_router::round_lengths(&mut p, &lib, &nets)
        );
    } else if a.get(4).is_some_and(|x| x == "--dense") {
        board_engine_rs::auto_router::tune_dense_groups(&mut p, &lib, &groups)
            .expect("dense tuning failed");
    } else if a.get(4).is_some_and(|x| x == "--generate") {
        for group in &groups {
            let target = group.iter().map(|n| length(&p, n)).fold(0., f64::max);
            let mut plain = vec![];
            for signal in group {
                if signal.len() == 1 {
                    plain.push(signal[0].clone());
                    continue;
                }
                let fixed = length(&p, signal) - net_total_length(&p, &signal[0]);
                match_lengths(
                    &mut p,
                    &lib,
                    &signal[..1],
                    Some(target - fixed),
                    0.001,
                    layers,
                );
            }
            if !plain.is_empty() {
                match_lengths(&mut p, &lib, &plain, Some(target), 0.001, layers);
            }
        }
    } else {
        eprintln!(
            "reconstructed {} nets",
            reconstruct_lengths(&mut p, &lib, &nets)
        );
    }
    for group in groups {
        let lengths: Vec<_> = group.iter().map(|n| length(&p, n)).collect();
        let span = lengths.iter().copied().fold(0., f64::max)
            - lengths.iter().copied().fold(f64::INFINITY, f64::min);
        eprintln!("{} spread {:.7} mm", group[0][0], span / 10.);
    }
    serde_json::to_writer(fs::File::create_new(&a[3]).unwrap(), &p).unwrap();
}
