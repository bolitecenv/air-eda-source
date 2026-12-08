use super::{
    store::{unique, Store},
    types::{self, Snapshot},
};
use serde_json::Value;
use std::{
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
// A child process gives cancellation and wall-time limits real kill semantics.
// The worker container supplies CPU/memory/PID limits; no native UI is needed.
pub fn run(dir: &Path) -> Result<(), String> {
    let mut store = Store::open(dir)?;
    let worker = unique();
    loop {
        store.heartbeat(&worker)?;
        store.clean_abandoned_work()?;
        if let Some((id, token, input)) = store.claim()? {
            let work = std::fs::canonicalize(&store.dir)
                .map_err(|e| e.to_string())?
                .join(format!("work-{id}-{token}"));
            let result = (|| -> Result<Value, String> {
                std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
                std::fs::write(work.join("input.json"), &input).map_err(|e| e.to_string())?;
                let parsed: Snapshot = serde_json::from_str(&input).map_err(|e| e.to_string())?;
                let is_emc = parsed.extension == super::emc::ID;
                let timeout = if let types::JobParameters::Emc(p) = &parsed.parameters {
                    p.validate(&parsed.project)?;
                    u64::from(
                        p.mesh_convergence
                            .as_ref()
                            .map(|m| m.time_budget_seconds)
                            .unwrap_or(1800),
                    ) + 60
                } else {
                    300
                };
                let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
                command
                    .arg("analysis-run")
                    .arg(work.join("input.json"))
                    .arg(work.join("output.json"))
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .current_dir(&work);
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    command.process_group(0);
                }
                let mut child = command.spawn().map_err(|e| e.to_string())?;
                let start = Instant::now();
                loop {
                    // Always kill/reap on DB failures as well as cancellation.
                    let control = (|| {
                        store.heartbeat(&worker)?;
                        store.renew(&id, &token)
                    })();
                    if !matches!(control, Ok(true))
                        || start.elapsed() > Duration::from_secs(timeout)
                    {
                        kill_tree(&mut child);
                        let _ = child.wait();
                        if matches!(control, Ok(true)) && is_emc {
                            if let Some(result) =
                                super::emc::interrupted_result(&work, "time_limit")
                            {
                                return Ok(result);
                            }
                        }
                        return Err(if start.elapsed() > Duration::from_secs(timeout) {
                            format!("analysis timed out after {timeout} seconds")
                        } else {
                            control
                                .err()
                                .unwrap_or_else(|| "cancelled or lease lost".into())
                        });
                    }
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            kill_tree(&mut child); // Reap any solver descendants even if the parent failed.
                            if !status.success() {
                                if is_emc {
                                    if let Some(result) =
                                        super::emc::interrupted_result(&work, "solver_failed")
                                    {
                                        return Ok(result);
                                    }
                                }
                                return Err(format!("analysis process exited {status} (resource limit or solver failure)"));
                            }
                            let value: Value = serde_json::from_slice(
                                &std::fs::read(work.join("output.json"))
                                    .map_err(|e| e.to_string())?,
                            )
                            .map_err(|e| e.to_string())?;
                            if let Some(error) = value["error"].as_str() {
                                return Err(error.into());
                            }
                            return Ok(value["result"].clone());
                        }
                        Ok(None) => std::thread::sleep(Duration::from_secs(1)),
                        Err(e) => {
                            kill_tree(&mut child);
                            let _ = child.wait();
                            return Err(e.to_string());
                        }
                    }
                }
            })();
            let _ = std::fs::remove_dir_all(&work);
            store.finish(&id, &token, result)?;
        } else {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}
pub fn child(input: &Path, output: &Path) -> Result<(), String> {
    let snapshot: Snapshot =
        serde_json::from_slice(&std::fs::read(input).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let result = match types::run(&snapshot) {
        Ok(result) => serde_json::json!({"result":result}),
        Err(error) => serde_json::json!({"error":error}),
    };
    let tmp = output.with_extension("tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec(&result).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, output).map_err(|e| e.to_string())
}

fn kill_tree(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.kill();
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    #[test]
    fn cancellation_kills_solver_descendants() {
        let work = std::env::temp_dir().join(format!("analysis-kill-{}", unique()));
        std::fs::create_dir_all(&work).unwrap();
        let mut child = Command::new("sh")
            .args(["-c", "(sleep 1; touch descendant-survived) & wait"])
            .current_dir(&work)
            .process_group(0)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        kill_tree(&mut child);
        child.wait().unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        assert!(!work.join("descendant-survived").exists());
        std::fs::remove_dir_all(work).unwrap();
    }
}
