#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;
#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    fn compute_now_ms() -> f64;
}
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub struct Instant(f64);
#[cfg(target_arch = "wasm32")]
impl Instant {
    pub fn now() -> Self {
        Self(unsafe { compute_now_ms() })
    }
    pub fn elapsed(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(((unsafe { compute_now_ms() } - self.0) / 1000.).max(0.))
    }
}
