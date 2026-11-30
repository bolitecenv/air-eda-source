use std::cell::RefCell;
#[derive(Default)]
struct State {
    input: Vec<u8>,
    snapshot: Option<super::Snapshot>,
    output: Vec<u8>,
}
thread_local! {static STATE:RefCell<State>=RefCell::new(State::default());}
#[no_mangle]
pub extern "C" fn board_input_buffer(len: u32) -> *mut u8 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if len > 32 * 1024 * 1024 {
            return std::ptr::null_mut();
        }
        s.input.resize(len as usize, 0);
        s.input.as_mut_ptr()
    })
}
#[no_mangle]
pub extern "C" fn board_load_snapshot() -> u32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.snapshot = serde_json::from_slice::<super::Snapshot>(&s.input)
            .ok()
            .filter(|v| v.engine_build == super::ENGINE_BUILD);
        s.input = vec![];
        u32::from(s.snapshot.is_some())
    })
}
#[no_mangle]
pub extern "C" fn board_run_job() -> u32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let result = s
            .snapshot
            .as_ref()
            .ok_or_else(|| "snapshot missing".to_string())
            .and_then(|snapshot| {
                serde_json::from_slice(&s.input)
                    .map_err(|e| e.to_string())
                    .and_then(|request| super::compute(snapshot, request))
            });
        s.input = vec![];
        s.output = serde_json::to_vec(&match result {
            Ok(output) => serde_json::json!({"output":output}),
            Err(error) => serde_json::json!({"error":error}),
        })
        .unwrap();
        s.output.len() as u32
    })
}
#[no_mangle]
pub extern "C" fn board_output_pointer() -> *const u8 {
    STATE.with(|s| s.borrow().output.as_ptr())
}

/// Build identity for release tooling; avoids relying on optimizer data layout.
#[no_mangle]
pub extern "C" fn board_engine_build_pointer() -> *const u8 {
    crate::ENGINE_BUILD.as_ptr()
}
