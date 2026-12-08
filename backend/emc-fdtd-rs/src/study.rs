//! The bounded mesh study and its cache (ported from the former
//! `emc_convergence.py` and `emc_cache.py`, same rules and files).
//!
//! Thresholds are engineering defaults, not an error bound or an EMC
//! standard. Two consecutive passing comparisons on the same frequencies and
//! angles are required; only normal completion can declare convergence.
use crate::model::{self, Failure, Model, Options};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub const MAX_WALL_SECONDS: u32 = 43_200;
pub const DEFAULT_SECONDS: u32 = 1800;
const REQUIRED_PASSES: u32 = 2;

fn thresholds() -> Value {
    json!({"peak_field_db":0.5,"radiated_power_relative":0.05,"s11_complex_absolute":0.02,"directivity_db":0.5,"pattern_peak_normalized":0.05})
}

pub fn atomic_json(path: &Path, value: &Value) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec(value)?)?;
    std::fs::rename(tmp, path)
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

pub fn quality(report: &Value) -> Vec<String> {
    let mut issues = Vec::new();
    if report["convergence"]["energy_decay_confirmed"] != true {
        issues.push("energy_decay");
    }
    if report["known_features_resolved"] == false {
        issues.push("feature_resolution");
    }
    if report["topology_check"]["resolved"] != true {
        issues.push("mesh_topology");
    }
    if report["port_model"]["resolved"] != true {
        issues.push("port_geometry");
    }
    for s in report["samples"].as_array().into_iter().flatten() {
        let keys = [
            "radiated_power_w",
            "accepted_power_w",
            "incident_power_w",
            "pattern_power_relative_error",
            "peak_e_dbuv_m",
            "directivity_dbi",
            "s11_real",
            "s11_imag",
        ];
        if !keys.iter().all(|k| f(&s[k]).is_finite()) {
            issues.push("nonfinite");
            continue;
        }
        let (prad, pacc, pinc) = (
            f(&s["radiated_power_w"]),
            f(&s["accepted_power_w"]),
            f(&s["incident_power_w"]),
        );
        if !(0. < prad && prad <= pacc * 1.05 && 0. < pacc && pacc <= pinc * 1.01) {
            issues.push("power_balance");
        }
        if f(&s["pattern_power_relative_error"]) > 0.05 {
            issues.push("angular_integral");
        }
    }
    let mut v: Vec<String> = issues.into_iter().map(String::from).collect();
    v.sort();
    v.dedup();
    v
}

pub fn compare(previous: &Value, current: &Value) -> Result<Value, String> {
    if previous["port_model"].is_object()
        && current["port_model"].is_object()
        && previous["port_model"] != current["port_model"]
    {
        return Err("mesh comparison changed the physical feed aperture".into());
    }
    let freqs = |r: &Value| -> Vec<Value> {
        r["samples"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| s["frequency_mhz"].clone())
            .collect()
    };
    if previous["theta_deg"] != current["theta_deg"]
        || previous["phi_deg"] != current["phi_deg"]
        || previous["distance_m"] != current["distance_m"]
        || freqs(previous) != freqs(current)
    {
        return Err(
            "mesh comparison requires identical frequencies, angles and observation distance"
                .into(),
        );
    }
    for key in ["domain_bounds_mm", "nf2ff_start_mm", "nf2ff_stop_mm"] {
        if previous["mesh"][key] != current["mesh"][key] {
            return Err("mesh study changed its physical domain or NF2FF surface".into());
        }
    }
    let mut issues: Vec<String> = quality(previous);
    issues.extend(quality(current));
    let (oz, nz) = (
        &previous["mesh"]["dielectric_cells"],
        &current["mesh"]["dielectric_cells"],
    );
    if let Some(old) = oz.as_array() {
        let refined = nz.as_array().is_some_and(|new| {
            new.len() == old.len() && new.iter().zip(old).all(|(a, b)| f(a) > f(b))
        });
        if !refined {
            issues.push("mesh_not_refined".into());
        }
    }
    let lines = |r: &Value| -> Vec<f64> {
        r["mesh"]["axis_lines"]
            .as_array()
            .into_iter()
            .flatten()
            .map(f)
            .collect()
    };
    if f(&current["mesh"]["requested_step_mm"]) >= f(&previous["mesh"]["requested_step_mm"])
        || lines(current)
            .iter()
            .zip(lines(previous))
            .any(|(a, b)| *a <= b)
    {
        issues.push("mesh_not_refined".into());
    }
    issues.sort();
    issues.dedup();
    let n_angles = current["theta_deg"].as_array().map_or(0, Vec::len)
        * current["phi_deg"].as_array().map_or(0, Vec::len);
    let mut rows = Vec::new();
    let empty = vec![];
    for (a, b) in previous["samples"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .zip(current["samples"].as_array().unwrap_or(&empty))
    {
        if a["incident_power_w"] != b["incident_power_w"] {
            return Err("mesh comparison requires identical incident power".into());
        }
        let flat = |s: &Value| -> Vec<f64> {
            s["e_rms_v_m"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|r| r.as_array().into_iter().flatten().map(f))
                .collect()
        };
        let (x, y) = (flat(a), flat(b));
        if x.len() != y.len()
            || x.len() != n_angles
            || !x.iter().chain(&y).all(|v| v.is_finite() && *v >= 0.)
        {
            return Err("invalid far-field sample grid".into());
        }
        let maxv = x.iter().chain(&y).copied().fold(1e-30, f64::max);
        let (pa, pb) = (f(&a["radiated_power_w"]), f(&b["radiated_power_w"]));
        let delta = json!({
            "peak_field_db": (f(&a["peak_e_dbuv_m"]) - f(&b["peak_e_dbuv_m"])).abs(),
            "radiated_power_relative": (pa - pb).abs() / pa.max(pb).max(1e-30),
            "s11_complex_absolute": (f(&a["s11_real"]) - f(&b["s11_real"])).hypot(f(&a["s11_imag"]) - f(&b["s11_imag"])),
            "directivity_db": (f(&a["directivity_dbi"]) - f(&b["directivity_dbi"])).abs(),
            "pattern_peak_normalized": x.iter().zip(&y).map(|(v, w)| (v - w).abs()).fold(0., f64::max) / maxv,
        });
        let t = thresholds();
        let passed = delta
            .as_object()
            .unwrap()
            .iter()
            .all(|(k, v)| f(v).is_finite() && f(v) <= f(&t[k]));
        rows.push(
            json!({"frequency_mhz":b["frequency_mhz"],"deltas":delta,"within_tolerance":passed}),
        );
    }
    let passed = issues.is_empty() && rows.iter().all(|r| r["within_tolerance"] == true);
    Ok(json!({"passed":passed,"issues":issues,"frequencies":rows}))
}

fn level_summary(report: &Value, level: usize, elapsed: f64) -> Value {
    let samples: Vec<Value> = report["samples"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let mut s = s.clone();
            s.as_object_mut().map(|o| o.remove("e_rms_v_m"));
            s
        })
        .collect();
    json!({"level":level,"mesh_step_mm":report["mesh"]["requested_step_mm"],"cells":report["mesh"]["cells"],
        "axis_lines":report["mesh"]["axis_lines"],"dielectric_cells":report["mesh"]["dielectric_cells"],
        "energy_decay_confirmed":report["convergence"]["energy_decay_confirmed"].as_bool().unwrap_or(false),
        "actual_timesteps":report["convergence"]["actual_timesteps"],"max_timesteps":report["convergence"]["max_timesteps"],
        "elapsed_seconds":(elapsed*100.).round()/100.,"issues":quality(report),"min_step_mm":report["mesh"]["min_step_mm"],
        "feature_resolution":report["feature_resolution"],"geometry_compaction":report["geometry_compaction"],
        "topology_check":report["topology_check"],"port_model":report["port_model"],"port_sampling":report["port_sampling"],
        "cache_hit":report["execution"]["cache_hit"].as_bool().unwrap_or(false),"samples":samples})
}

// --- cache -----------------------------------------------------------------

const MAX_ENTRIES: usize = 128;
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 2 * 1024 * 1024;

fn canonical(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), canonical(&m[k]));
            }
            Value::Object(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

pub fn digest(v: &Value) -> String {
    let text = serde_json::to_string(&canonical(v)).unwrap_or_default();
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

/// The cache key: the complete mesh/physics input, this engine's build, the
/// architecture and the configured solver build. Level count and wall-time
/// budget are ignored; a completed (decayed) solve also ignores the step cap.
pub fn cache_key(model: &Value, completed: bool, solver_build: &str) -> String {
    let mut m = model.clone();
    if let Some(o) = m["parameters"]["mesh_convergence"].as_object_mut() {
        o.remove("time_budget_seconds");
        o.remove("max_levels");
    }
    if completed {
        m["parameters"]
            .as_object_mut()
            .map(|o| o.remove("max_timesteps"));
    }
    digest(
        &json!({"schema": if completed {2} else {1}, "model": m, "engine": crate::BUILD,
                   "architecture": std::env::consts::ARCH, "native_build": solver_build}),
    )
}

fn ended_before_limit(report: &Value, limit: u64) -> bool {
    let c = &report["convergence"];
    match (c["actual_timesteps"].as_u64(), c["max_timesteps"].as_u64()) {
        (Some(steps), Some(original)) => {
            c["energy_decay_confirmed"] == true && steps > 0 && steps < limit.min(original)
        }
        _ => false,
    }
}

fn read(cache: &Path, key: &str) -> Option<Value> {
    let path = cache.join(format!("{key}.json"));
    if std::fs::metadata(&path).ok()?.len() > MAX_ENTRY_BYTES {
        return None;
    }
    let entry: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let mut report = entry["report"].clone();
    if entry["key"] != key || entry["report_sha256"] != digest(&report) {
        return None;
    }
    if report["samples"].as_array().is_none_or(|s| s.is_empty()) {
        return None;
    }
    report["status"] = json!("unverified");
    report["convergence"]["mesh_verified"] = json!(false);
    report["convergence"].as_object_mut()?.remove("mesh_check");
    report["execution"] =
        json!({"cache_hit":true,"cache_key":key,"computed_at":entry["computed_at"]});
    Some(report)
}

fn write(cache: &Path, key: &str, report: &Value) {
    let _ = (|| -> Option<()> {
        std::fs::create_dir_all(cache).ok()?;
        let mut clean = report.clone();
        clean.as_object_mut()?.remove("execution");
        clean["convergence"].as_object_mut()?.remove("mesh_check");
        clean["convergence"]["mesh_verified"] = json!(false);
        clean["status"] = json!("unverified");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs_f64();
        let computed_at = report["execution"]["computed_at"].as_f64().unwrap_or(now);
        let entry = json!({"key":key,"computed_at":computed_at,"report_sha256":digest(&clean),"report":clean});
        let data = serde_json::to_vec(&entry).ok()?;
        if data.len() as u64 > MAX_ENTRY_BYTES {
            return None;
        }
        let tmp = cache.join(format!("{key}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, data).ok()?;
        std::fs::rename(&tmp, cache.join(format!("{key}.json"))).ok()?;
        let mut entries: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(cache)
            .ok()?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| {
                let m = e.metadata().ok()?;
                Some((m.modified().ok()?, m.len(), e.path()))
            })
            .collect();
        entries.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut total = 0;
        for (i, (_, size, path)) in entries.into_iter().enumerate() {
            total += size;
            if i >= MAX_ENTRIES || total > MAX_BYTES {
                let _ = std::fs::remove_file(path);
            }
        }
        Some(())
    })();
}

pub fn lookup(cache: &Path, model: &Value, solver_build: &str) -> Option<Value> {
    let limit = model["parameters"]["max_timesteps"].as_u64()?;
    if let Some(report) = read(cache, &cache_key(model, false, solver_build)) {
        if ended_before_limit(&report, limit) {
            write(cache, &cache_key(model, true, solver_build), &report);
        }
        return Some(report);
    }
    let report = read(cache, &cache_key(model, true, solver_build))?;
    ended_before_limit(&report, limit).then_some(report)
}

pub fn store(cache: &Path, model: &Value, report: &Value, solver_build: &str) {
    let limit = model["parameters"]["max_timesteps"].as_u64().unwrap_or(0);
    let completed = ended_before_limit(report, limit);
    write(cache, &cache_key(model, completed, solver_build), report);
}

// --- study -----------------------------------------------------------------

pub struct StudyOptions {
    pub threads: usize,
    pub cache_dir: Option<PathBuf>,
    pub solver_build: String,
    /// The physical wall-time cap of the host (the study budget never exceeds it).
    pub max_wall_seconds: u32,
}

/// Run the configured study (or one mesh when the study is disabled) and
/// write `dest`, with checkpoints and `emc-progress.json` beside it.
pub fn run(model_value: &Value, dest: &Path, options: &StudyOptions) -> Result<Value, Failure> {
    let model: Model = serde_json::from_value(model_value.clone()).map_err(|e| Failure {
        reason: "solver_failed",
        detail: e.to_string(),
    })?;
    let enabled = model
        .parameters
        .mesh_convergence
        .as_ref()
        .is_some_and(|c| c.enabled);
    if enabled && model.parameters.output_xy_mm.is_some() {
        return Err(Failure {
            reason: "solver_failed",
            detail: "far-field mesh convergence cannot certify two-port results".into(),
        });
    }
    if !enabled {
        let mut quiet = |_: &Value| {};
        let mut o = Options {
            threads: options.threads,
            deadline: None,
            progress: &mut quiet,
            solver_build: options.solver_build.clone(),
        };
        return model::solve(&model, &mut o);
    }
    run_study(&model, model_value, dest, options)
}

fn run_study(
    model: &Model,
    model_value: &Value,
    dest: &Path,
    options: &StudyOptions,
) -> Result<Value, Failure> {
    let dir = dest.parent().unwrap_or(Path::new("."));
    let progress_path = dir.join("emc-progress.json");
    let _ = std::fs::remove_file(dest);
    let _ = std::fs::remove_file(&progress_path);
    let c = model.parameters.mesh_convergence.clone().unwrap();
    let maximum = c.max_levels as usize;
    let factor = c.refinement_factor;
    if !(3..=6).contains(&maximum) || ![1.25, 1.5, 2.0].contains(&factor) {
        return Err(Failure {
            reason: "solver_failed",
            detail: "invalid mesh study limits".into(),
        });
    }
    let budget = c.time_budget_seconds;
    if !(300..=options.max_wall_seconds).contains(&budget) {
        return Err(Failure {
            reason: "solver_failed",
            detail: format!(
                "mesh study time budget must be 300..{} seconds",
                options.max_wall_seconds
            ),
        });
    }
    let max_seconds = budget as f64;
    let started = Instant::now();
    let base = model.parameters.mesh_step_mm;
    let mut study = json!({"state":"running","stop_reason":null,"thresholds":thresholds(),
        "required_consecutive_passes":REQUIRED_PASSES,"consecutive_passes":0,"max_levels":maximum,
        "refinement_factor":factor,"levels":[],"comparisons":[],
        "scope":"mesh only; fixed air/PML geometry, source, materials, frequency and angular samples",
        "wall_time_limit_seconds":max_seconds});
    let mut latest: Option<Value> = None;
    let publish = |latest: &mut Option<Value>,
                   study: &Value,
                   level: usize,
                   step: f64,
                   stage: Option<&Value>| {
        let _ = atomic_json(
            &progress_path,
            &json!({"current_level":level,"current_mesh_step_mm":step,"mesh_check":study,"stage":stage}),
        );
        if let (Some(l), None) = (latest.as_mut(), stage) {
            l["status"] = json!("unverified");
            l["convergence"]["mesh_verified"] = json!(false);
            l["convergence"]["mesh_check"] = study.clone();
            let _ = atomic_json(dest, l);
        }
    };
    let mut completed_all = true;
    for index in 0..maximum {
        let scale = factor.powi(index as i32);
        let step = base / scale;
        let remaining = max_seconds - started.elapsed().as_secs_f64();
        if step < 0.05 || remaining <= 0. {
            study["state"] = json!("incomplete");
            study["stop_reason"] = json!(if step < 0.05 {
                "minimum_step"
            } else {
                "time_limit"
            });
            completed_all = false;
            break;
        }
        publish(&mut latest, &study, index + 1, step, None);
        let mut variant = model_value.clone();
        variant["parameters"]["mesh_step_mm"] = json!(step);
        let steps = ((model.parameters.max_timesteps as f64) * scale)
            .ceil()
            .min(1_000_000.) as u64;
        variant["parameters"]["max_timesteps"] = json!(steps);
        variant["_mesh_study"] = json!({"scale":scale,"base_step_mm":base});
        let stage_started = Instant::now();
        let attempt: Result<Value, Failure> = (|| {
            if let Some(cache) = &options.cache_dir {
                if let Some(report) = lookup(cache, &variant, &options.solver_build) {
                    if report["mesh"]["cells"].as_u64().unwrap_or(0) > model::MAX_CELLS as u64 {
                        return Err(Failure {
                            reason: "mesh_limit",
                            detail: format!(
                                "cached grid has {} cells (limit {})",
                                report["mesh"]["cells"],
                                model::MAX_CELLS
                            ),
                        });
                    }
                    return Ok(report);
                }
            }
            let parsed: Model = serde_json::from_value(variant.clone()).map_err(|e| Failure {
                reason: "solver_failed",
                detail: e.to_string(),
            })?;
            let level = index + 1;
            let mut on_progress = |info: &Value| {
                let mut info = info.clone();
                info["elapsed_seconds"] =
                    json!((stage_started.elapsed().as_secs_f64() * 10.).round() / 10.);
                let _ = atomic_json(
                    &progress_path,
                    &json!({"current_level":level,"current_mesh_step_mm":step,"mesh_check":study,"stage":info}),
                );
            };
            let mut o = Options {
                threads: options.threads,
                deadline: Some(Instant::now() + std::time::Duration::from_secs_f64(remaining)),
                progress: &mut on_progress,
                solver_build: options.solver_build.clone(),
            };
            let report = model::solve(&parsed, &mut o)?;
            if let Some(cache) = &options.cache_dir {
                store(cache, &variant, &report, &options.solver_build);
            }
            Ok(report)
        })();
        let report = match attempt {
            Ok(r) => r,
            Err(e) => {
                if latest.is_none() {
                    return Err(e);
                }
                study["state"] = json!("incomplete");
                study["stop_reason"] = json!(e.reason);
                let detail: String = e
                    .detail
                    .chars()
                    .rev()
                    .take(1500)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                study["detail"] = json!(detail);
                completed_all = false;
                break;
            }
        };
        let summary = level_summary(&report, index + 1, stage_started.elapsed().as_secs_f64());
        study["levels"].as_array_mut().unwrap().push(summary);
        if let Some(prev) = &latest {
            let mut comparison = compare(prev, &report).map_err(|e| Failure {
                reason: "solver_failed",
                detail: e,
            })?;
            comparison["from_level"] = json!(index);
            comparison["to_level"] = json!(index + 1);
            let passed = comparison["passed"] == true;
            study["comparisons"]
                .as_array_mut()
                .unwrap()
                .push(comparison);
            let passes = if passed {
                study["consecutive_passes"].as_u64().unwrap() + 1
            } else {
                0
            };
            study["consecutive_passes"] = json!(passes);
        }
        let decayed = report["convergence"]["energy_decay_confirmed"] == true;
        latest = Some(report);
        publish(&mut latest, &study, index + 1, step, None);
        if !decayed {
            study["state"] = json!("incomplete");
            study["stop_reason"] = json!("numerical_quality");
            study["detail"] = json!("Time-domain energy has not decayed. Increase maximum timesteps before refining the mesh; completed decayed meshes can be reused.");
            completed_all = false;
            break;
        }
        if study["consecutive_passes"].as_u64().unwrap() >= REQUIRED_PASSES as u64 {
            study["state"] = json!("converged");
            study["stop_reason"] = json!("criteria_met");
            completed_all = false;
            break;
        }
        let levels = study["levels"].as_array().unwrap().len();
        let remaining_levels = maximum - levels;
        let clean = |key: &str| {
            study[key]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["issues"].as_array().is_none_or(|i| i.is_empty()))
        };
        if levels >= 3
            && remaining_levels > 0
            && study["consecutive_passes"].as_u64().unwrap() + (remaining_levels as u64)
                < REQUIRED_PASSES as u64
            && clean("levels")
            && clean("comparisons")
        {
            study["state"] = json!("not_converged");
            study["stop_reason"] = json!("insufficient_remaining_levels");
            study["skipped_levels"] = json!(remaining_levels);
            completed_all = false;
            break;
        }
    }
    if completed_all {
        if latest.as_ref().is_some_and(|l| !quality(l).is_empty()) {
            study["state"] = json!("incomplete");
            study["stop_reason"] = json!("numerical_quality");
        } else {
            study["state"] = json!("not_converged");
            study["stop_reason"] = json!("level_limit");
        }
    }
    let Some(mut latest) = latest else {
        return Err(Failure {
            reason: match study["stop_reason"].as_str() {
                Some("minimum_step") => "minimum_step",
                _ => "time_limit",
            },
            detail: "no mesh completed within the study limits".into(),
        });
    };
    study["elapsed_seconds"] = json!((started.elapsed().as_secs_f64() * 100.).round() / 100.);
    let converged = study["state"] == "converged";
    latest["status"] = json!(if converged { "estimated" } else { "unverified" });
    latest["convergence"]["mesh_verified"] = json!(converged);
    latest["convergence"]["mesh_check"] = study.clone();
    let mut warnings: Vec<Value> = latest["warnings"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|w| !w.as_str().unwrap_or("").starts_with("Single mesh:"))
        .collect();
    warnings.push(json!(
        "Mesh comparisons do not establish air/PML, angular, material or EMC-compliance accuracy."
    ));
    latest["warnings"] = json!(warnings);
    let _ = atomic_json(dest, &latest);
    let _ = atomic_json(
        &progress_path,
        &json!({"current_level":study["levels"].as_array().unwrap().len(),"mesh_check":study}),
    );
    Ok(latest)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn report(step: f64, lines: [u64; 3], peak: f64) -> Value {
        json!({"port_model":{"kind":"finite-square","resolved":true},"theta_deg":[0,90],"phi_deg":[0],"distance_m":3.0,
            "known_features_resolved":true,"topology_check":{"resolved":true},
            "mesh":{"requested_step_mm":step,"axis_lines":lines,"dielectric_cells":[(12.0/step) as u64],"domain_bounds_mm":[[0,1]],"nf2ff_start_mm":null,"nf2ff_stop_mm":null},
            "convergence":{"energy_decay_confirmed":true},
            "samples":[{"frequency_mhz":1000.0,"incident_power_w":0.001,"accepted_power_w":0.0009,"radiated_power_w":0.0005,
                "pattern_power_relative_error":0.01,"peak_e_dbuv_m":peak,"directivity_dbi":2.0,"s11_real":0.1,"s11_imag":0.0,
                "e_rms_v_m":[[0.001],[0.002]]}]})
    }
    #[test]
    fn comparison_needs_refinement_and_matching_results() {
        let a = report(1.0, [100, 100, 50], 80.0);
        let b = report(0.66, [150, 150, 75], 80.2);
        let c = compare(&a, &b).unwrap();
        assert_eq!(c["passed"], true, "{c}");
        let far = report(0.44, [200, 200, 100], 81.0);
        assert_eq!(compare(&b, &far).unwrap()["passed"], false);
        assert!(compare(&b, &a).unwrap()["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i == "mesh_not_refined"));
    }
    #[test]
    fn digests_ignore_key_order() {
        assert_eq!(
            digest(&json!({"a":1,"b":[{"y":1,"x":2}]})),
            digest(&json!({"b":[{"x":2,"y":1}],"a":1}))
        );
    }
}
