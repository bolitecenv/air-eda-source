/// Merging a keyed record the operator is editing with the one the server sent.
///
/// The sheet's overlays — wire routes, label placements, annotations — are each
/// a `Record<key, value>` held locally and written back on a debounce. A project
/// refresh can arrive at any moment, including mid-drag and in the gap between a
/// write going out and its echo coming back, and adopting it wholesale snaps
/// whatever is in hand back to where it used to be.
///
/// So an incoming record is adopted key by key: the server wins wherever the
/// operator has not touched anything, and the local value stands wherever they
/// have. It is the same "baseline vs live" merge `useSchematicController` runs
/// for symbol placements — the two are separate only because the placements are
/// written back by the controller and these by the canvas.

/// Whether `current[key]` differs from what the server last confirmed — that is,
/// a local edit is in flight, or its write has not echoed back into the project
/// yet, and so must not be clobbered by an incoming one.
export function isRecordKeyDirty<T>(
  key: string,
  current: Record<string, T>,
  baseline: Record<string, T>,
): boolean {
  return JSON.stringify(current[key]) !== JSON.stringify(baseline[key]);
}

/// Adopts the server's value for every key that is not locally dirty, and keeps
/// the local value for every key that is.
export function mergeDirtyRecord<T>(
  incoming: Record<string, T>,
  current: Record<string, T>,
  baseline: Record<string, T>,
): Record<string, T> {
  const merged: Record<string, T> = {};
  const keys = new Set([...Object.keys(incoming), ...Object.keys(current), ...Object.keys(baseline)]);
  for (const key of keys) {
    if (isRecordKeyDirty(key, current, baseline)) {
      if (current[key] !== undefined) {
        merged[key] = current[key];
      }
    } else if (incoming[key] !== undefined) {
      merged[key] = incoming[key];
    }
  }
  return merged;
}
