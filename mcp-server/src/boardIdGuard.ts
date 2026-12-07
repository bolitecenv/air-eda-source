import type { ChangeSetOperation } from "./apiClient.js";

export interface BoardObjectIds {
  traceIds: Iterable<string>;
  viaIds: Iterable<string>;
}

/**
 * Reject implicit PCB object replacement. The backend treats add_trace/add_via
 * with an existing id as an update, which is unsafe for agent-issued routes.
 */
export function assertNoImplicitBoardIdReplacement(
  operations: ChangeSetOperation[],
  existing: BoardObjectIds,
): void {
  const existingTraceIds = new Set(existing.traceIds);
  const existingViaIds = new Set(existing.viaIds);
  const addedTraceIds = new Set<string>();
  const addedViaIds = new Set<string>();
  const removedTraceIds = new Set<string>();
  const removedViaIds = new Set<string>();

  for (const operation of operations) {
    if (operation.op === "remove_trace") {
      removedTraceIds.add(operation.trace_id);
      continue;
    }
    if (operation.op === "remove_via") {
      removedViaIds.add(operation.via_id);
      continue;
    }
    if (operation.op === "add_trace") {
      const id = operation.trace.id;
      if (addedTraceIds.has(id)) {
        throw new Error(`Board trace ID collision: ${id}. Each add_trace ID may appear only once per changeset.`);
      }
      addedTraceIds.add(id);
      if (existingTraceIds.has(id) && !removedTraceIds.has(id)) {
        throw new Error(`Board trace ID collision: ${id}. Remove this trace first in the same changeset before adding it to explicitly replace it.`);
      }
      continue;
    }
    if (operation.op === "add_via") {
      const id = operation.via.id;
      if (addedViaIds.has(id)) {
        throw new Error(`Board via ID collision: ${id}. Each add_via ID may appear only once per changeset.`);
      }
      addedViaIds.add(id);
      if (existingViaIds.has(id) && !removedViaIds.has(id)) {
        throw new Error(`Board via ID collision: ${id}. Remove this via first in the same changeset before adding it to explicitly replace it.`);
      }
    }
  }
}

export function hasBoardObjectAdditions(operations: ChangeSetOperation[]): boolean {
  return operations.some((operation) => operation.op === "add_trace" || operation.op === "add_via");
}
