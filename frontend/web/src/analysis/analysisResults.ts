/** Common result metadata and presentation adapters. Solver fields stay typed in
 * their own adapters; far-field angles must never be treated as PCB coordinates. */
import { type TextLookup } from '../common/catalog';
export const resultAdapters = {
  'dc-current-voltage': { kind: 'dc', nameKey: 'analysis.dc-current-voltage.name', visualization: 'board-scalar', noteKey: 'analysis.dc-current-voltage.note' },
  'thermal-steady-2d5': { kind: 'thermal', nameKey: 'analysis.thermal-steady-2d5.name', visualization: 'board-scalar', noteKey: 'analysis.thermal-steady-2d5.note' },
  'dc-loss': { kind: 'thermal', nameKey: 'analysis.dc-loss.name', visualization: 'board-scalar', noteKey: 'analysis.dc-loss.note' },
  'emc-radiation-openems': { kind: 'radiation', nameKey: 'analysis.emc-radiation-openems.name', visualization: 'far-field-polar', noteKey: 'analysis.emc-radiation-openems.note' },
} as const;
export type ResultExtension = keyof typeof resultAdapters;
export function resultAdapter(extension: string) { return Object.prototype.hasOwnProperty.call(resultAdapters, extension) ? resultAdapters[extension as ResultExtension] : undefined; }
export function localizedResultAdapter(extension: string, text: TextLookup) {
  const adapter = resultAdapter(extension);
  return adapter && { name: text(adapter.nameKey), note: text(adapter.noteKey) };
}
export type SavedResult = { id: string; extension: string };
export type ResultSummary = SavedResult & { status: string; created: number; stale?: boolean; error?: string | null;
  parameters?: { output_xy_mm?: [number, number] | null; ambient_c?: number; frequencies_mhz?: number[] };
  result?: { model?: string; status: string; warnings?: string[]; max_temperature_c?: number; generated_w?: number; distance_m?: number; dc_reports?: { result: { copper_loss_w: number } }[]; samples?: { frequency_mhz: number; peak_e_dbuv_m: number }[] } | null;
};
const selectionKey = (projectId: string) => `air-eda:analysis-result:${projectId}`;
export function savedAnalysisResult(projectId: string): SavedResult | null {
  try {
    const raw = localStorage.getItem(selectionKey(projectId));
    if (raw) { const result = JSON.parse(raw); return typeof result.id === 'string' && resultAdapter(result.extension) ? result : null; }
    const legacy = localStorage.getItem(`air-eda:thermal-result:${projectId}`);
    return legacy ? { id: legacy, extension: 'thermal-steady-2d5' } : null;
  } catch { return null; }
}
export function rememberAnalysisResult(projectId: string, result: SavedResult | null) {
  try {
    if (result) localStorage.setItem(selectionKey(projectId), JSON.stringify({ id: result.id, extension: result.extension }));
    else localStorage.removeItem(selectionKey(projectId));
    localStorage.removeItem(`air-eda:thermal-result:${projectId}`);
  } catch { /* Viewing still works without storage. */ }
}
export type AnalysisViewRequest = { id: string; job_id: string | null; extension: string | null; visible: boolean; allow_unverified: boolean; opacity: number; layer?: string | null; frequency_index?: number | null };
