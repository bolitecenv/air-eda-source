import type { PcbLayerId, PcbSegment } from './types';

/**
 * A trace end whose only same-net copper is a pour. The backend classifies
 * these with the exact rule `DFM_DANGLING_TRACE` uses to accept a pour as a
 * destination (pad, then via, then another trace, then pour), so a marker and
 * the DRC never disagree about which ends are connected.
 */
export type RenderPourEntry = {
  trace_id: string;
  x: number;
  y: number;
  net: string;
  layer: PcbLayerId;
  zone_ids: string[];
};

export type LivePourEntry = RenderPourEntry & { width: number };

// Canvas units (10 = 1 mm); the backend echoes saved coordinates unchanged.
const SAME_POINT = 1e-6;

/**
 * Keep only the entries the board in hand still has: the trace exists on the
 * same layer and one of its ends is still at the classified point. A drag
 * moves a trace end before the render model refreshes, and a marker left at
 * the old point would claim a pour contact the moved end no longer has.
 */
export function livePourEntries(
  entries: readonly RenderPourEntry[],
  traces: readonly PcbSegment[],
  visibleLayers: ReadonlySet<PcbLayerId>,
): LivePourEntry[] {
  if (entries.length === 0) return [];
  const byId = new Map(traces.map((trace) => [trace.id, trace]));
  const at = (x: number, y: number, entry: RenderPourEntry) =>
    Math.abs(x - entry.x) <= SAME_POINT && Math.abs(y - entry.y) <= SAME_POINT;
  return entries.flatMap((entry) => {
    const trace = byId.get(entry.trace_id);
    if (!trace || trace.layer !== entry.layer || !visibleLayers.has(trace.layer)) return [];
    if (!at(trace.x1, trace.y1, entry) && !at(trace.x2, trace.y2, entry)) return [];
    return [{ ...entry, width: trace.width }];
  });
}

export function pourEntryTitle(entry: RenderPourEntry, layerName: string): string {
  const zones = entry.zone_ids.length > 0 ? ` (${entry.zone_ids.join(', ')})` : '';
  return `${entry.net} ベタ接続 · ${layerName}${zones} — trace ${entry.trace_id}`;
}
