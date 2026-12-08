//! Native outbound-only PC application. No Docker, shell commands, or downloaded job code.
use super::{policy::BUILD, store::now};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
const EXTENSIONS: &[&str] = &[
    "dc-current-voltage",
    "dc-loss",
    "thermal-steady-2d5",
    super::emc::ID,
];
fn extensions() -> Vec<&'static str> {
    EXTENSIONS.to_vec()
}
const LIMIT: u64 = 65 * 1024 * 1024;
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(unix)]
extern "C" fn interrupted(_: libc::c_int) {
    STOP.store(true, std::sync::atomic::Ordering::Relaxed);
}
#[cfg(feature = "local-web")]
pub(super) fn stop_with_parent() {
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        STOP.store(true, std::sync::atomic::Ordering::Relaxed);
    });
}
pub(super) fn stopping(root: &Path) -> bool {
    STOP.load(std::sync::atomic::Ordering::Relaxed) || root.join("stop").exists()
}

pub(super) fn valid_server(raw: &str) -> Result<String, String> {
    let url = url::Url::parse(raw).map_err(|_| "Invalid server URL")?;
    let local = url.host_str().is_some_and(|h| {
        h == "localhost"
            || h.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if !(url.scheme() == "https" || url.scheme() == "http" && local)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("Use a server HTTPS origin (HTTP only for localhost).".into());
    }
    Ok(url.as_str().trim_end_matches('/').into())
}
fn private_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn save(path: &Path, v: &Value) -> Result<(), String> {
    let temp = path.with_extension("next");
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&temp).map_err(|e| e.to_string())?;
    f.write_all(v.to_string().as_bytes())
        .map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    fs::rename(temp, path).map_err(|e| e.to_string())
}
fn read(path: &Path) -> Result<Value, String> {
    let raw = fs::read(path).map_err(|e| e.to_string())?;
    serde_json::from_slice(&raw).map_err(|e| e.to_string())
}
fn status(root: &Path, state: &str, detail: &str, extra: Value) {
    let _ = save(
        &root.join("status.json"),
        &json!({"state":state,"detail":detail,"updated":now(),"pid":std::process::id(),"build":BUILD,"extra":extra}),
    );
}
fn lock(root: &Path, name: &str) -> Result<fs::File, String> {
    let mut o = fs::OpenOptions::new();
    o.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let f = o.open(root.join(name)).map_err(|e| e.to_string())?;
    f.try_lock()
        .map_err(|_| "This connection is already running.")?;
    Ok(f)
}
fn post(server: &str, path: &str, token: Option<&str>, value: Value) -> Result<Value, String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(15))
        .build();
    let mut request = agent
        .post(&format!("{server}{path}"))
        .set("Content-Type", "application/json");
    if let Some(t) = token {
        request = request.set("Authorization", &format!("Bearer {t}"));
    }
    let response = match request.send_string(&value.to_string()) {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => {
            return Err(format!(
                "HTTP {code}: reconnect or update the analysis app; check access in AIR-eda."
            ))
        }
        Err(_) => return Err("Cannot contact AIR-eda. Check your connection.".into()),
    };
    let mut body = Vec::new();
    response
        .into_reader()
        .take(LIMIT + 1)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    if body.len() as u64 > LIMIT {
        return Err("Response exceeds size limit.".into());
    }
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}
pub(crate) fn open_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let command = "/usr/bin/open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let command = "xdg-open";
    #[cfg(windows)]
    let command = "explorer.exe";
    Command::new(command)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
fn get<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].as_str())
}
fn root_for(server: &str, project: &str, args: &[String]) -> Result<PathBuf, String> {
    let base = if let Some(p) = get(args, "--data-dir") {
        PathBuf::from(p)
    } else {
        #[cfg(target_os = "macos")]
        let base = PathBuf::from(std::env::var_os("HOME").ok_or("Home directory unavailable")?)
            .join("Library/Application Support");
        #[cfg(all(unix, not(target_os = "macos")))]
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or(
                PathBuf::from(std::env::var_os("HOME").ok_or("Home directory unavailable")?)
                    .join(".local/share"),
            );
        #[cfg(windows)]
        let base =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Local app data unavailable")?);
        base.join("AIR-eda Analysis")
    };
    let root =
        base.join(&crate::project_archive::hash(format!("{server}\n{project}").as_bytes())[..24]);
    private_dir(&root)?;
    Ok(root)
}
fn worker_start(root: &Path) -> Result<(), String> {
    // Only our worker's advisory lock controls liveness; never kill a guessed PID.
    if lock(root, "worker.lock").is_err() {
        return Ok(());
    }
    let _ = fs::remove_file(root.join("stop"));
    let log = root.join("app.log");
    if fs::metadata(&log).is_ok_and(|m| m.len() > 1024 * 1024) {
        let _ = fs::remove_file(&log);
    }
    let mut o = fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let log = o.open(log).map_err(|e| e.to_string())?;
    Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .args(["pc-app", "worker", "--connection"])
        .arg(root)
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
pub fn command(args: &[String]) -> Result<(), String> {
    if args.first().is_some_and(|v| v == "worker") {
        return worker(Path::new(
            get(args, "--connection").ok_or("connection required")?,
        ));
    }
    if args.first().is_some_and(|v| v == "capabilities") {
        println!(
            "{}",
            json!({"build":BUILD,"extensions":extensions(),"docker_required":false,"python_required":false})
        );
        return Ok(());
    }
    let server = valid_server(
        get(args, "--server")
            .ok_or("Usage: pc-app connect|status|stop --server URL --project ID")?,
    )?;
    let project = get(args, "--project").ok_or("project required")?;
    if !crate::workspace::valid_id(project) {
        return Err("Invalid project ID".into());
    }
    let root = root_for(&server, project, args)?;
    match args.first().map(String::as_str) {
        Some("status") => {
            let running = lock(&root, "worker.lock").is_err();
            let mut s = read(&root.join("status.json")).unwrap_or(json!({"state":"not_connected"}));
            s["running"] = json!(running);
            println!("{s}");
            Ok(())
        }
        Some("stop") => {
            fs::write(root.join("stop"), b"stop").map_err(|e| e.to_string())?;
            println!("Stop requested.");
            Ok(())
        }
        Some("connect") => {
            let _guard = lock(&root, "connect.lock")?;
            if lock(&root, "worker.lock").is_err() {
                println!("Already running. Check Web connection status.");
                return Ok(());
            }
            if let Ok(config) = read(&root.join("connection.json")) {
                if config["build"] == BUILD && config["expires"].as_i64().unwrap_or(0) > now() {
                    let token = config["token"].as_str().ok_or("Invalid saved credential")?;
                    if post(
                        &server,
                        "/api/v1/analysis/runner/claim",
                        Some(token),
                        json!({"build":BUILD,"extensions":[]}),
                    )
                    .is_ok()
                    {
                        worker_start(&root)?;
                        println!("Reconnected.");
                        return Ok(());
                    }
                }
            }
            let pair = post(
                &server,
                "/api/v1/analysis/pc/start",
                None,
                json!({"project_id":project,"build":BUILD}),
            )?;
            let verification = pair["verification_uri"]
                .as_str()
                .ok_or("Missing verification URL")?;
            let url = url::Url::parse(verification).map_err(|e| e.to_string())?;
            if url.origin() != url::Url::parse(&server).unwrap().origin() {
                return Err("Verification origin mismatch".into());
            }
            status(
                &root,
                "awaiting_approval",
                "Web画面で接続を許可してください。",
                json!({"verification_uri":verification,"server":server,"project":project}),
            );
            println!("Approve this PC in the browser: {verification}");
            std::io::stdout().flush().map_err(|e| e.to_string())?;
            if !args.iter().any(|v| v == "--no-browser") {
                open_browser(verification)?;
            }
            let start = Instant::now();
            loop {
                if start.elapsed() > Duration::from_secs(600) {
                    status(
                        &root,
                        "expired",
                        "接続許可が時間切れになりました。再接続してください。",
                        json!({}),
                    );
                    return Err("Approval expired.".into());
                }
                std::thread::sleep(Duration::from_secs(3));
                let reply = post(
                    &server,
                    "/api/v1/analysis/pc/poll",
                    None,
                    json!({"device_code":pair["device_code"]}),
                )?;
                if reply["status"] == "approved" {
                    let config = &reply["config"];
                    if config["server"] != server
                        || config["project_id"] != project
                        || config["build"] != BUILD
                    {
                        return Err("Connection identity mismatch".into());
                    }
                    save(&root.join("connection.json"), config)?;
                    worker_start(&root)?;
                    println!("AIR-eda Analysis connected. Docker is not required.");
                    return Ok(());
                }
            }
        }
        _ => Err("Unknown PC app command".into()),
    }
}
struct Solver(Child, #[cfg(windows)] super::pc_windows::Job);
impl Drop for Solver {
    fn drop(&mut self) {
        #[cfg(windows)]
        self.1.terminate();
        #[cfg(unix)]
        unsafe {
            libc::kill(-(self.0.id() as i32), libc::SIGKILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn size(path: &Path) -> u64 {
    fs::read_dir(path)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                size(&p)
            } else {
                e.metadata().map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}
pub(super) fn solve(
    root: &Path,
    job: &Value,
    mut renew: impl FnMut(Option<Value>) -> Result<bool, String>,
) -> Result<Value, String> {
    let id = job["id"]
        .as_str()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("Invalid job ID")?;
    if job["build"] != BUILD
        || !extensions().contains(&job["input"]["extension"].as_str().unwrap_or(""))
    {
        return Err("Unsupported solver build or extension".into());
    }
    let timeout = job["timeout_seconds"]
        .as_u64()
        .filter(|s| *s > 0 && *s <= 43260)
        .ok_or("Invalid timeout")?;
    let work = root.join(format!("work-{id}"));
    private_dir(&work)?;
    let result = (|| -> Result<Value, String> {
        if job["input"].to_string().len() as u64 > LIMIT {
            return Err("Input too large".into());
        }
        save(&work.join("input.json"), &job["input"])?;
        if !renew(None)? {
            return Err("Job cancelled".into());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut cmd = Command::new(exe);
        cmd.arg("analysis-run")
            .arg(work.join("input.json"))
            .arg(work.join("output.json"))
            .current_dir(&work)
            .env_clear()
            .env("RAYON_NUM_THREADS", "2")
            .env("TMPDIR", &work)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if job["input"]["extension"] == super::emc::ID {
            let cache = root.join("emc-cache");
            private_dir(&cache)?;
            cmd.env("AIR_EDA_EMC_CACHE_DIR", &cache)
                .env("AIR_EDA_EMC_THREADS", "4");
        }
        #[cfg(unix)]
        let cpu_budget = timeout
            * if job["input"]["extension"] == super::emc::ID {
                4
            } else {
                2
            }
            + 5;
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
            unsafe {
                cmd.pre_exec(move || {
                    let cpu = libc::rlimit {
                        rlim_cur: cpu_budget,
                        rlim_max: cpu_budget,
                    };
                    if libc::setrlimit(libc::RLIMIT_CPU, &cpu) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let file = libc::rlimit {
                        rlim_cur: 64 * 1024 * 1024,
                        rlim_max: 64 * 1024 * 1024,
                    };
                    if libc::setrlimit(libc::RLIMIT_FSIZE, &file) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        #[cfg(windows)]
        {
            for key in ["SystemRoot", "WINDIR"] {
                if let Some(value) = std::env::var_os(key) {
                    cmd.env(key, value);
                }
            }
            cmd.env("TEMP", &work).env("TMP", &work);
        }
        #[cfg(unix)]
        let mut child = Solver(cmd.spawn().map_err(|e| e.to_string())?);
        #[cfg(windows)]
        let mut child = {
            // Child waits before executing any solver code; attach the job first.
            let gate = work.join("job-ready");
            let _ = fs::remove_file(&gate);
            cmd.env("AIR_EDA_PC_JOB_GATE", &gate);
            let job = super::pc_windows::Job::new()?;
            let mut process = cmd.spawn().map_err(|e| e.to_string())?;
            if let Err(e) = job.attach(&process) {
                let _ = process.kill();
                let _ = process.wait();
                return Err(e);
            }
            let solver = Solver(process, job);
            fs::write(gate, b"ready").map_err(|e| e.to_string())?;
            solver
        };
        let started = Instant::now();
        let mut heartbeat = Instant::now();
        #[cfg(unix)]
        let mut memory_check = Instant::now();
        loop {
            if stopping(root) {
                return Err("Stopped on this PC".into());
            }
            if started.elapsed() > Duration::from_secs(timeout) || size(&work) > 512 * 1024 * 1024 {
                // Kill every child before collecting completed mesh levels.
                drop(child);
                if job["input"]["extension"] == super::emc::ID {
                    if let Some(v) = super::emc::interrupted_result(&work, "pc_resource_budget") {
                        return Ok(v);
                    }
                }
                return Err("PC calculation exceeded its time or disk budget".into());
            }
            #[cfg(unix)]
            if memory_check.elapsed() > Duration::from_secs(1) {
                // Count every process in the isolated solver group.
                let out = Command::new("/bin/ps")
                    .args(["-axo", "pgid=,rss="])
                    .output()
                    .map_err(|_| "Cannot monitor solver memory")?;
                if !out.status.success() {
                    return Err("Cannot monitor solver memory".into());
                }
                if super::pc_runtime::group_rss(
                    &String::from_utf8_lossy(&out.stdout),
                    child.0.id(),
                )? > 2 * 1024 * 1024
                {
                    return Err("PC solver exceeded the 2 GiB memory budget".into());
                }
                memory_check = Instant::now();
            }
            if heartbeat.elapsed() > Duration::from_secs(5) {
                let path = work.join("emc-progress.json");
                let progress = if fs::metadata(&path).is_ok_and(|m| m.len() < 1024 * 1024) {
                    read(&path).ok()
                } else {
                    None
                };
                if !renew(progress)? {
                    return Err("Job cancelled or access revoked".into());
                }
                heartbeat = Instant::now();
            }
            if let Some(exit) = child.0.try_wait().map_err(|e| e.to_string())? {
                if !exit.success() {
                    return Err("Native solver failed".into());
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let output = work.join("output.json");
        if fs::metadata(&output).map_err(|e| e.to_string())?.len() > 32 * 1024 * 1024 {
            return Err("Result exceeds size limit".into());
        }
        let value = read(&output)?;
        if let Some(error) = value["error"].as_str() {
            return Err(error.into());
        }
        Ok(value["result"].clone())
    })();
    let _ = fs::remove_dir_all(&work);
    result
}
fn execute(root: &Path, server: &str, token: &str, job: &Value) -> Result<(), String> {
    let control = json!({"job":job["id"],"claim":job["claim"]});
    let result = solve(root, job, |progress| {
        let mut request = control.clone();
        if let Some(value) = progress {
            request["progress"] = value;
        }
        Ok(post(
            server,
            "/api/v1/analysis/runner/renew",
            Some(token),
            request,
        )?["active"]
            == true)
    });
    let mut payload = control;
    match result {
        Ok(v) => payload["result"] = v,
        Err(e) => payload["error"] = json!(e),
    }
    payload["metrics"] = json!({"execution":"user_pc_native","build":BUILD,"os":std::env::consts::OS,"arch":std::env::consts::ARCH});
    if job["input"]["extension"] == super::emc::ID {
        payload["metrics"]["solver_build"] = json!(emc_fdtd_rs::BUILD);
    }
    for attempt in 0..3 {
        match post(
            server,
            "/api/v1/analysis/runner/finish",
            Some(token),
            payload.clone(),
        ) {
            Ok(v) if v["accepted"] == true => return Ok(()),
            Ok(_) => return Err("Result rejected: cancelled, expired, or revoked".into()),
            Err(e) if attempt == 2 => return Err(e),
            _ => std::thread::sleep(Duration::from_secs(2)),
        }
    }
    Err("Unable to deliver result".into())
}
fn worker(root: &Path) -> Result<(), String> {
    #[cfg(unix)]
    unsafe {
        libc::signal(
            libc::SIGTERM,
            interrupted as *const () as libc::sighandler_t,
        );
        libc::signal(libc::SIGINT, interrupted as *const () as libc::sighandler_t);
    }
    let _guard = lock(root, "worker.lock")?;
    let config = read(&root.join("connection.json"))?;
    let server = valid_server(config["server"].as_str().ok_or("Invalid server")?)?;
    let token = config["token"]
        .as_str()
        .filter(|s| s.len() == 64)
        .ok_or("Invalid credential")?;
    if config["build"] != BUILD {
        return Err("Update the app and reconnect".into());
    }
    let mut delay = 10;
    loop {
        if stopping(root) {
            status(root, "stopped", "このPCでの計算を停止しました。", json!({}));
            return Ok(());
        }
        let response = post(
            &server,
            "/api/v1/analysis/runner/claim",
            Some(token),
            json!({"build":BUILD,"extensions":extensions()}),
        );
        match response {
            Ok(v) => {
                delay = 10;
                if v["job"].is_object() {
                    status(
                        root,
                        "running",
                        "PCで計算中",
                        json!({"job_id":v["job"]["id"]}),
                    );
                    if let Err(e) = execute(root, &server, token, &v["job"]) {
                        status(root, "error", &e, json!({}));
                        continue;
                    }
                }
                status(
                    root,
                    "connected",
                    "接続中・解析を待っています。",
                    json!({"server":server,"project":config["project_id"],"extensions":extensions()}),
                );
            }
            Err(e) => {
                status(root, "error", &e, json!({}));
                if e.starts_with("HTTP 401")
                    || e.starts_with("HTTP 403")
                    || e.starts_with("HTTP 409")
                {
                    return Err(e);
                }
                delay = (delay * 2).min(60);
            }
        }
        for _ in 0..delay {
            if stopping(root) {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}
/// Windows children cannot begin computation until their kill-on-close job is attached.
pub(super) fn await_solver_gate() -> Result<(), String> {
    #[cfg(windows)]
    if let Some(path) = std::env::var_os("AIR_EDA_PC_JOB_GATE") {
        let start = Instant::now();
        while !Path::new(&path).is_file() {
            if start.elapsed() > Duration::from_secs(10) {
                return Err("Solver job attachment timed out".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        std::env::remove_var("AIR_EDA_PC_JOB_GATE");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn connection_lock_and_status_replacement_are_portable() {
        let root = std::env::temp_dir().join(format!("air-pc-lock-{}", std::process::id()));
        private_dir(&root).unwrap();
        let guard = lock(&root, "worker.lock").unwrap();
        assert!(lock(&root, "worker.lock").is_err());
        save(&root.join("status.json"), &json!({"state":"first"})).unwrap();
        save(&root.join("status.json"), &json!({"state":"second"})).unwrap();
        assert_eq!(read(&root.join("status.json")).unwrap()["state"], "second");
        drop(guard);
        drop(lock(&root, "worker.lock").unwrap());
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn origins_are_strict() {
        for u in ["http://127.0.0.1:15173", "https://air-eda.example"] {
            assert!(valid_server(u).is_ok());
        }
        for u in [
            "http://evil.example",
            "https://u:p@example.com",
            "https://example.com/path",
            "file:///tmp/x",
            "https://example.com?token=x",
        ] {
            assert!(valid_server(u).is_err());
        }
    }
}
