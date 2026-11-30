use core_rs::{ChangeSetOperation, Project};
use std::collections::BTreeMap;
pub fn board_copper_diff_operations(before: &Project, after: &Project) -> Vec<ChangeSetOperation> {
    let mut operations = Vec::new();
    let before_traces = before
        .board
        .traces
        .iter()
        .map(|trace| (trace.id.clone(), serde_json::to_value(trace).unwrap()))
        .collect::<BTreeMap<_, _>>();
    let after_traces = after
        .board
        .traces
        .iter()
        .map(|trace| (trace.id.clone(), serde_json::to_value(trace).unwrap()))
        .collect::<BTreeMap<_, _>>();
    for (trace_id, old) in &before_traces {
        if after_traces.get(trace_id) != Some(old) {
            operations.push(ChangeSetOperation::RemoveTrace {
                trace_id: trace_id.clone(),
            });
        }
    }
    for trace in &after.board.traces {
        if before_traces.get(&trace.id) != Some(&serde_json::to_value(trace).unwrap()) {
            operations.push(ChangeSetOperation::AddTrace {
                trace: trace.clone(),
            });
        }
    }
    let before_vias = before
        .board
        .vias
        .iter()
        .map(|via| (via.id.clone(), serde_json::to_value(via).unwrap()))
        .collect::<BTreeMap<_, _>>();
    let after_vias = after
        .board
        .vias
        .iter()
        .map(|via| (via.id.clone(), serde_json::to_value(via).unwrap()))
        .collect::<BTreeMap<_, _>>();
    for (via_id, old) in &before_vias {
        if after_vias.get(via_id) != Some(old) {
            operations.push(ChangeSetOperation::RemoveVia {
                via_id: via_id.clone(),
            });
        }
    }
    for via in &after.board.vias {
        if before_vias.get(&via.id) != Some(&serde_json::to_value(via).unwrap()) {
            operations.push(ChangeSetOperation::AddVia { via: via.clone() });
        }
    }

    operations
}
