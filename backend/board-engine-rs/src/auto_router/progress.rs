// Auto-router submodule: progress.
// Split from mod.rs; see mod.rs for the module graph and re-exports.
// Items are moved verbatim; cross-module references resolve via
// `pub use` re-exports in the parent module.
use core_rs::{BoardTrace, BoardVia};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Live status of one auto-route run, readable by the web editor so it can show
/// parallelisation + progress while the router works in the background.
#[derive(Debug, Clone, Serialize)]
pub struct AutorouteProgress {
    pub running: bool,
    /// "starting" | "routing" | "done" | "cancelled" | "error"
    pub status: String,
    /// Steps of the rip-up & retry engine consumed so far.
    pub step: usize,
    /// Total work budget (steps) — the router stops once it reaches this.
    pub total_steps: usize,
    /// Connections committed so far.
    pub routed: usize,
    /// Total connections in this run.
    pub total_conns: usize,
    /// Size of the Rayon worker pool used for parallel A* / verification.
    pub threads: usize,
    pub elapsed_ms: u64,
    /// Net currently being routed (last reported).
    pub current_net: String,
    /// Optimiser: which pattern trial is running / how many in total.
    pub trial: usize,
    pub trials: usize,
    /// Human-readable completion message (set when done).
    pub message: String,
    /// Live copper committed so far while routing is running, so the web editor
    /// can render the wiring as it is being built. Cleared on completion.
    pub partial_traces: Vec<BoardTrace>,
    pub partial_vias: Vec<BoardVia>,
}

impl AutorouteProgress {
    pub fn idle() -> Self {
        Self {
            running: false,
            status: "idle".to_string(),
            step: 0,
            total_steps: 0,
            routed: 0,
            total_conns: 0,
            threads: 0,
            elapsed_ms: 0,
            current_net: String::new(),
            trial: 0,
            trials: 0,
            message: String::new(),
            partial_traces: Vec::new(),
            partial_vias: Vec::new(),
        }
    }
}

/// Handle used by the router to report progress into a shared per-project slot.
#[derive(Clone)]
pub struct ProgressReporter {
    shared: Option<Arc<std::sync::Mutex<HashMap<String, AutorouteProgress>>>>,
    project_id: String,
    /// Set by the cancel endpoint; the router polls it between connections.
    cancel: Option<Arc<AtomicBool>>,
}

impl ProgressReporter {
    pub fn new(
        shared: Option<Arc<std::sync::Mutex<HashMap<String, AutorouteProgress>>>>,
        project_id: String,
    ) -> Self {
        Self {
            shared,
            project_id,
            cancel: None,
        }
    }

    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    pub fn cancellation_flag(&self) -> Option<Arc<AtomicBool>> {
        self.cancel.clone()
    }

    pub fn report(&self, update: impl FnOnce(&mut AutorouteProgress)) {
        if let Some(shared) = &self.shared {
            if let Ok(mut map) = shared.lock() {
                if let Some(slot) = map.get_mut(&self.project_id) {
                    update(slot);
                    #[cfg(target_arch = "wasm32")]
                    emit_browser_progress(slot);
                }
            }
        }
    }

    pub fn mark_started(&self, threads: usize, total_conns: usize, total_steps: usize) {
        self.report(|p| {
            p.running = true;
            p.status = "routing".to_string();
            p.threads = threads;
            p.total_conns = total_conns;
            p.total_steps = total_steps;
            p.step = 0;
            p.routed = 0;
            p.trial = 1;
            p.trials = 1;
            p.message = "配線中…".to_string();
            p.partial_traces = Vec::new();
            p.partial_vias = Vec::new();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reporter_sees_the_cancel_flag_only_when_wired() {
        let flag = Arc::new(AtomicBool::new(false));
        let reporter = ProgressReporter::new(None, "p".into()).with_cancel(flag.clone());
        assert!(!reporter.is_cancelled());
        flag.store(true, Ordering::SeqCst);
        assert!(reporter.is_cancelled());
        assert!(reporter.clone().is_cancelled());
        assert!(!ProgressReporter::new(None, "p".into()).is_cancelled());
    }
}

#[cfg(target_arch = "wasm32")]
fn emit_browser_progress(progress: &AutorouteProgress) {
    use std::cell::Cell;
    thread_local! {
        static LAST: Cell<f64> = const { Cell::new(-1000.) };
        static LAST_TRACES: Cell<usize> = const { Cell::new(0) };
    }
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn compute_now_ms() -> f64;
        fn compute_progress(pointer: *const u8, length: u32);
    }
    let now = unsafe { compute_now_ms() };
    LAST.with(|last| {
        LAST_TRACES.with(|last_traces| {
            let first_live_batch = !progress.partial_traces.is_empty() && last_traces.get() == 0;
            if now - last.get() >= 100. || !progress.running || first_live_batch {
                last.set(now);
                last_traces.set(progress.partial_traces.len());
                let bytes = serde_json::to_vec(progress).unwrap();
                unsafe { compute_progress(bytes.as_ptr(), bytes.len() as u32) }
            }
        });
    });
}
