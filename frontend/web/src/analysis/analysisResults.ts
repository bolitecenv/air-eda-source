/** Common result metadata and presentation adapters. Solver fields stay typed in
 * their own adapters; far-field angles must never be treated as PCB coordinates. */
import { type TextLookup } from '../common/catalog';
export const resultAdapters = {
  'dc-current-voltage': { kind: 'dc', name: 'DC電流・電圧降下', visualization: 'board-scalar', note: '固定温度の抵抗モデルによる電流・電圧降下です。', englishName: 'DC current and voltage drop', englishNote: 'Current and voltage drop from a fixed-temperature resistance model.' },
  'thermal-steady-2d5': { kind: 'thermal', name: '温度分布', visualization: 'board-scalar', note: '保存時の条件による基板温度です。部品の接合温度ではありません。', englishName: 'Board temperature', englishNote: 'Board temperature under the saved conditions. Component junction temperatures are outside this model.' },
  'dc-loss': { kind: 'thermal', name: 'DC損失分布', visualization: 'board-scalar', note: '銅箔の局所損失を表示します。温度分布ではありません。', englishName: 'DC loss distribution', englishNote: 'Shows local copper loss.' },
  'emc-radiation-openems': { kind: 'radiation', name: '電磁解析', visualization: 'far-field-polar', note: '保存された励振ポートを中心に遠方界の方向パターンを表示します。基板表面の電界強度ではありません。', englishName: 'Electromagnetic analysis', englishNote: 'Shows the far-field pattern around the saved excitation port. The pattern represents radiation direction, not electric field strength on the board surface.' },
} as const;
export type ResultExtension = keyof typeof resultAdapters;
export function resultAdapter(extension: string) { return Object.prototype.hasOwnProperty.call(resultAdapters, extension) ? resultAdapters[extension as ResultExtension] : undefined; }
export function localizedResultAdapter(extension: string, text: TextLookup) {
  const adapter = resultAdapter(extension);
  return adapter && { name: text(adapter.name, adapter.englishName), note: text(adapter.note, adapter.englishNote) };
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
