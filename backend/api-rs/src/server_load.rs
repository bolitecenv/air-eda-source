//! What the API process is computing, and how much open-ended search it
//! takes on at once.
//!
//! Interactive candidates are computed in the browser; the server computes a
//! search (auto-route, auto-place, length tuning, BGA fan-out planning,
//! placement re-route) only when an API or MCP client asks for one. On the
//! shared production host those searches are admitted through a few slots
//! and the rayon pool is capped, so one board cannot take every core. Checks,
//! previews and saves are never refused here: they are the server's gate.
//!
//! Every request that takes a second or more, every search and every request
//! the client abandons is logged with its duration, and a sampler logs the
//! process CPU time with what was in flight whenever the process was busy.
use crate::AppState;
use axum::{
    extract::{Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const SLOW_REQUEST: Duration = Duration::from_secs(1);
const SAMPLE_EVERY: Duration = Duration::from_secs(60);
/// CPU seconds per sample above which the sampler reports.
const BUSY_CPU_SECONDS: f64 = 5.0;
/// Hosted defaults: searches admitted at once, and rayon threads.
const HOSTED_SLOTS: usize = 2;
const HOSTED_THREADS: usize = 8;
const RETRY_AFTER_SECONDS: u64 = 30;

/// POST routes under `/api/v1/projects/:id` whose work is a whole-board
/// search. Tuning one trace (`length-tune`) is bounded and also confirms an
/// edit made in the editor, so it is not among them.
const SEARCHES: &[&str] = &[
    "/agents/preview",
    "/autoroute",
    "/autoroute/match-lengths",
    "/autoroute/match-diff-pairs",
    "/fix-shorts",
    "/board/auto-place",
    "/board/placement-autoroute-preview",
    "/board/bga-fanout-plan",
    "/board/pour/neck-repair-preview",
    "/board/pour/island-stitch-preview",
];

/// An editor waiting for simulation requests (`GET .../simulation/runs`).
/// It is held open on purpose, so it is neither slow nor abandoned work.
pub(crate) fn is_editor_wait(method: &Method, path: &str) -> bool {
    method == Method::GET
        && path
            .strip_prefix("/api/v1/projects/")
            .and_then(|rest| rest.find('/').map(|i| &rest[i..]))
            == Some("/simulation/runs")
}

pub(crate) fn is_search(method: &Method, path: &str) -> bool {
    method == Method::POST
        && path
            .strip_prefix("/api/v1/projects/")
            .and_then(|rest| rest.find('/').map(|i| &rest[i..]))
            .is_some_and(|tail| SEARCHES.contains(&tail))
}

/// Cap the rayon pool. `RAYON_NUM_THREADS` wins when set; otherwise
/// `AIR_EDA_COMPUTE_THREADS`, defaulting to a cap in hosted mode only, so a
/// local server keeps every core. Call before anything uses rayon.
pub(crate) fn configure_threads(hosted: bool) {
    if std::env::var_os("RAYON_NUM_THREADS").is_some() {
        return;
    }
    let wanted = match std::env::var("AIR_EDA_COMPUTE_THREADS") {
        Ok(raw) => match raw.trim().parse::<usize>() {
            Ok(n) if n > 0 => Some(n),
            _ => {
                tracing::warn!("ignoring AIR_EDA_COMPUTE_THREADS={raw:?}: not a positive integer");
                None
            }
        },
        Err(_) => hosted.then_some(HOSTED_THREADS),
    };
    let Some(n) = wanted else { return };
    let available = std::thread::available_parallelism().map_or(n, |v| v.get());
    let n = n.min(available).max(1);
    match rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .build_global()
    {
        Ok(()) => tracing::info!("compute threads: {n} of {available}"),
        Err(error) => tracing::warn!("compute threads not capped: {error}"),
    }
}

#[derive(Clone)]
struct Running {
    what: String,
    started: Instant,
    search: bool,
}

/// The process's view of its own load: search slots and what is running.
pub(crate) struct ServerLoad {
    slots: Option<Arc<Semaphore>>,
    slot_count: usize,
    next: AtomicU64,
    running: Mutex<BTreeMap<u64, Running>>,
}

impl Default for ServerLoad {
    fn default() -> Self {
        Self::new(0)
    }
}

// Reserve room for the editor. These are admission estimates, not RSS limits.
fn local_slots() -> usize {
    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
    let budget = std::env::var("AIR_EDA_COMPUTE_MEMORY_MB")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|v| *v > 0);
    #[cfg(target_os = "linux")]
    let total = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("MemTotal:"))?
                .split_whitespace()
                .nth(1)?
                .parse::<usize>()
                .ok()
        })
        .map(|kb| kb / 1024);
    #[cfg(target_os = "macos")]
    let total = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8(o.stdout)
                .ok()?
                .trim()
                .parse::<usize>()
                .ok()
        })
        .map(|b| b / 1048576);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let total: Option<usize> = None;
    (cpus / 2)
        .min(budget.unwrap_or(total.unwrap_or(12288) / 2) / 3072)
        .clamp(1, 4)
}

impl ServerLoad {
    /// `slots == 0` admits every search.
    pub(crate) fn new(slots: usize) -> Self {
        Self {
            slots: (slots > 0).then(|| Arc::new(Semaphore::new(slots))),
            slot_count: slots,
            next: AtomicU64::new(0),
            running: Mutex::new(BTreeMap::new()),
        }
    }

    #[cfg(air_eda_local)]
    pub(crate) fn capacity(&self) -> serde_json::Value {
        serde_json::json!({"limit":self.slot_count,"free":self.slots.as_ref().map(|s|s.available_permits())})
    }

    /// `AIR_EDA_COMPUTE_SLOTS` (0 = no limit); in hosted mode it defaults
    /// to a small number, locally to an estimate from CPU and memory.
    pub(crate) fn from_env(hosted: bool) -> Self {
        let slots = match std::env::var("AIR_EDA_COMPUTE_SLOTS") {
            Ok(raw) => raw.trim().parse::<usize>().unwrap_or_else(|_| {
                tracing::warn!("ignoring AIR_EDA_COMPUTE_SLOTS={raw:?}: not an integer");
                if hosted {
                    HOSTED_SLOTS
                } else {
                    local_slots()
                }
            }),
            Err(_) if hosted => HOSTED_SLOTS,
            Err(_) => local_slots(),
        };
        if slots > 0 {
            tracing::info!("search slots: {slots}");
        }
        Self::new(slots)
    }

    fn begin(self: &Arc<Self>, what: String, search: bool) -> Ticket {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.running.lock().unwrap().insert(
            id,
            Running {
                what,
                started: Instant::now(),
                search,
            },
        );
        Ticket {
            load: self.clone(),
            id,
        }
    }

    /// What is running now, longest first: `"POST /api/... (73 s)"`.
    pub(crate) fn describe(&self) -> Vec<String> {
        let mut running: Vec<Running> = self.running.lock().unwrap().values().cloned().collect();
        running.sort_by_key(|r| r.started);
        running
            .iter()
            .map(|r| {
                format!(
                    "{}{} ({} s)",
                    if r.search { "search " } else { "" },
                    r.what,
                    r.started.elapsed().as_secs()
                )
            })
            .collect()
    }
}

/// Removes its entry from the running list when dropped.
pub(crate) struct Ticket {
    load: Arc<ServerLoad>,
    id: u64,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.load.running.lock().unwrap().remove(&self.id);
    }
}

/// A search's admission: its slot and its place in the running list.
pub(crate) struct Admission {
    _permit: Option<OwnedSemaphorePermit>,
    _ticket: Ticket,
}

/// Handed to a search handler through the request extensions. A handler
/// whose work outlives the response (an async auto-route) takes the
/// admission into that work; otherwise it ends with the response.
#[derive(Clone)]
pub(crate) struct SearchAdmission(Arc<Mutex<Option<Admission>>>);

impl SearchAdmission {
    pub(crate) fn take(&self) -> Option<Admission> {
        self.0.lock().unwrap().take()
    }
}

/// Logs a request the client gave up on (the handler future was dropped).
struct Watch {
    what: String,
    started: Instant,
    done: bool,
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.done {
            tracing::info!(
                target: "api_rs::requests",
                "{} abandoned by the client after {:.1} s",
                self.what,
                self.started.elapsed().as_secs_f64()
            );
        }
    }
}

fn busy(slots: usize) -> Response {
    let mut response = (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({
            "error": format!(
                "The server is already running {slots} searches (auto-route, placement, length tuning or fan-out planning); retry in about {RETRY_AFTER_SECONDS} s."
            ),
            "code": "COMPUTE_BUSY",
            "retry_after_seconds": RETRY_AFTER_SECONDS,
        })),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(RETRY_AFTER_SECONDS));
    response
}

/// Middleware: admit searches, track and log requests.
pub(crate) async fn track(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let load = state.server_load.clone();
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    if is_editor_wait(&method, &path) {
        return next.run(request).await;
    }
    let search = is_search(&method, &path);
    let permit = match (&load.slots, search) {
        (Some(slots), true) => match slots.clone().try_acquire_owned() {
            Ok(permit) => Some(permit),
            Err(_) => {
                tracing::info!(
                    target: "api_rs::requests",
                    "{method} {path} refused: all {} search slots busy",
                    load.slot_count
                );
                return busy(load.slot_count);
            }
        },
        _ => None,
    };
    let what = format!("{method} {path}");
    let admission = SearchAdmission(Arc::new(Mutex::new(Some(Admission {
        _permit: permit,
        _ticket: load.begin(what.clone(), search),
    }))));
    if search {
        request.extensions_mut().insert(admission.clone());
    }
    let mut watch = Watch {
        what,
        started: Instant::now(),
        done: false,
    };
    let response = next.run(request).await;
    watch.done = true;
    let elapsed = watch.started.elapsed();
    drop(admission.take());
    if search || elapsed >= SLOW_REQUEST {
        tracing::info!(
            target: "api_rs::requests",
            "{} -> {} in {:.1} s",
            watch.what,
            response.status().as_u16(),
            elapsed.as_secs_f64()
        );
    }
    response
}

/// User plus system CPU time of this process, in seconds.
#[cfg(unix)]
fn cpu_seconds() -> f64 {
    // SAFETY: getrusage only writes the struct it is given.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
            return 0.0;
        }
        usage
    };
    let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
    seconds(usage.ru_utime) + seconds(usage.ru_stime)
}

#[cfg(windows)]
fn cpu_seconds() -> f64 {
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentProcess, GetProcessTimes},
    };
    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the pseudo-handle is for this process and the four outputs are writable.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    if ok == 0 {
        return 0.0;
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    (ticks(kernel) + ticks(user)) as f64 / 10_000_000.0
}

/// Resident memory in MiB from the Linux process filesystem.
#[cfg(target_os = "linux")]
fn rss_mib() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf has no preconditions.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(pages * page.max(0) as u64 / (1024 * 1024))
}

#[cfg(not(target_os = "linux"))]
fn rss_mib() -> Option<u64> {
    None
}

/// Every minute, log the CPU the process used when it was busy, with the
/// requests and background auto-routes running at that moment. CPU with
/// nothing in flight points at work that outlived its request.
pub(crate) fn start_sampler(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SAMPLE_EVERY);
        tick.tick().await;
        let mut last = cpu_seconds();
        loop {
            tick.tick().await;
            let now = cpu_seconds();
            let used = now - last;
            last = now;
            if used < BUSY_CPU_SECONDS {
                continue;
            }
            let mut running = state.server_load.describe();
            let routes: Vec<String> = state
                .autoroute_progress
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, p)| p.running)
                .map(|(id, p)| format!("auto-route {id} ({})", p.status))
                .collect();
            running.extend(routes);
            let rss = rss_mib()
                .map(|m| format!(", rss {m} MiB"))
                .unwrap_or_default();
            let running = if running.is_empty() {
                "nothing in flight".to_owned()
            } else {
                running.join("; ")
            };
            tracing::info!(
                target: "api_rs::load",
                "cpu {used:.0} s in the last {} s{rss}; {running}",
                SAMPLE_EVERY.as_secs()
            );
        }
    });
}

#[cfg(test)]
#[path = "server_load/tests.rs"]
mod tests;
