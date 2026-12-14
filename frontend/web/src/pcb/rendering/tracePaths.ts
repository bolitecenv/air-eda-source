import { traceCommand } from '../traceArc';
import type { PcbSegment } from '../types';

/** Hit testing continues to use the original segments. Batch SVG paint only. */
export function tracePaths(traces: readonly PcbSegment[], opacity: (trace: PcbSegment) => number) {
  const groups = new Map<string, { width: number; opacity: number; commands: string[] }>();
  for (const trace of traces) {
    const alpha = opacity(trace), key = `${trace.width}:${alpha}`;
    let group = groups.get(key);
    if (!group) { group = { width: trace.width, opacity: alpha, commands: [] }; groups.set(key, group); }
    group.commands.push(traceCommand(trace));
  }
  return Array.from(groups, ([key, group]) => ({key, width: group.width, opacity: group.opacity, d: group.commands.join(' ')}));
}
