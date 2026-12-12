//! Small, single-worker ABI. Rust owns all buffers: JS writes only into the
//! input slice returned by input_buffer, then reads output after preview.
//! No allocator/free pairing or unsafe pointer reconstruction is needed.
use super::Snapshot;
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Input {
    Route(Snapshot),
    Drag(crate::drag::Snapshot),
    Bus(crate::bus::Snapshot),
}
impl Input {
    fn build(&self) -> &str {
        match self {
            Self::Route(s) => &s.engine_build,
            Self::Drag(s) => &s.engine_build,
            Self::Bus(s) => &s.engine_build,
        }
    }
    fn preview(&self, x: f64, y: f64) -> serde_json::Value {
        match self {
            Self::Route(s) => serde_json::to_value(s.preview(x, y)).unwrap_or_default(),
            Self::Drag(s) => serde_json::to_value(s.preview(x, y)).unwrap_or_default(),
            Self::Bus(s) => serde_json::to_value(s.preview(x, y)).unwrap_or_default(),
        }
    }
    fn preview_for_via(&self, x: f64, y: f64) -> serde_json::Value {
        match self {
            Self::Route(s) => serde_json::to_value(s.preview_for_via(x, y)).unwrap_or_default(),
            Self::Drag(s) => serde_json::to_value(s.preview(x, y)).unwrap_or_default(),
            Self::Bus(s) => serde_json::to_value(s.preview(x, y)).unwrap_or_default(),
        }
    }
    fn check_via(&self, x: f64, y: f64) -> Option<crate::via_clearance::ViaClearanceViolation> {
        match self {
            Self::Route(s) => s.check_via(x, y),
            Self::Drag(_) | Self::Bus(_) => None,
        }
    }
}
use std::cell::RefCell;
#[derive(Default)]
struct State {
    input: Vec<u8>,
    snapshot: Option<Input>,
    output: Vec<u8>,
}
thread_local! { static STATE:RefCell<State> = RefCell::new(State::default()); }
#[no_mangle]
pub extern "C" fn input_buffer(len: u32) -> *mut u8 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.snapshot = None;
        // A bounded snapshot; an unexpectedly large board falls back to API.
        if len > 32 * 1024 * 1024 {
            return std::ptr::null_mut();
        }
        s.input.resize(len as usize, 0);
        s.input.as_mut_ptr()
    })
}
#[no_mangle]
pub extern "C" fn load_snapshot() -> u32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.snapshot = serde_json::from_slice::<Input>(&s.input)
            .ok()
            .filter(|v| v.build() == super::ENGINE_BUILD);
        s.input = Vec::new();
        u32::from(s.snapshot.is_some())
    })
}
#[no_mangle]
pub extern "C" fn preview(x: f64, y: f64) -> u32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let result = s.snapshot.as_ref().map(|v| v.preview(x, y));
        s.output = serde_json::to_vec(&result).unwrap_or_else(|_| b"null".to_vec());
        s.output.len() as u32
    })
}
#[no_mangle]
pub extern "C" fn preview_for_via(x: f64, y: f64) -> u32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let result = s.snapshot.as_ref().map(|v| v.preview_for_via(x, y));
        s.output = serde_json::to_vec(&result).unwrap_or_else(|_| b"null".to_vec());
        s.output.len() as u32
    })
}
#[no_mangle]
pub extern "C" fn check_via(x: f64, y: f64) -> u32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let result = s.snapshot.as_ref().and_then(|v| v.check_via(x, y));
        s.output = serde_json::to_vec(&result).unwrap_or_else(|_| b"null".to_vec());
        s.output.len() as u32
    })
}
#[no_mangle]
pub extern "C" fn output_pointer() -> *const u8 {
    STATE.with(|s| s.borrow().output.as_ptr())
}

/// Build identity for release tooling; avoids relying on optimizer data layout.
#[no_mangle]
pub extern "C" fn route_engine_build_pointer() -> *const u8 {
    crate::ENGINE_BUILD.as_ptr()
}
