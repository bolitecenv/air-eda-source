//! WebAssembly exports: the caller writes the netlist into the input buffer,
//! runs it, and reads JSON `{"result": Raw}` or `{"error": "..."}` from the
//! output. Calls are sequential within one instance.
use std::cell::RefCell;

#[derive(Default)]
struct State {
    input: Vec<u8>,
    output: Vec<u8>,
}

thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }

/// Largest netlist accepted (the API refuses larger requests anyway).
const MAX_INPUT: u32 = 8 * 1024 * 1024;

#[no_mangle]
pub extern "C" fn sim_input_buffer(len: u32) -> *mut u8 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if len > MAX_INPUT {
            return std::ptr::null_mut();
        }
        s.input.resize(len as usize, 0);
        s.input.as_mut_ptr()
    })
}

/// Simulate the netlist in the input buffer; returns the output length.
#[no_mangle]
pub extern "C" fn sim_run() -> u32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let result = std::str::from_utf8(&s.input)
            .map_err(|e| e.to_string())
            .and_then(crate::simulate);
        s.input = Vec::new();
        s.output = match result {
            Ok(raw) => serde_json::to_vec(&serde_json::json!({ "result": raw })),
            Err(error) => serde_json::to_vec(&serde_json::json!({ "error": error })),
        }
        .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}").into_bytes());
        s.output.len() as u32
    })
}

#[no_mangle]
pub extern "C" fn sim_output_pointer() -> *const u8 {
    STATE.with(|s| s.borrow().output.as_ptr())
}

/// Build identity (64 hex characters) for release tooling.
#[no_mangle]
pub extern "C" fn sim_engine_build_pointer() -> *const u8 {
    crate::BUILD.as_ptr()
}
