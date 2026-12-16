import type { useText } from '../common/language';
import { downloadText } from '../common/downloadFiles';
import { formatGerberExportError } from '../common/gerberExport';

// The backend builds the BOM (same grouping the CLI/MCP see) — the browser
// just downloads it, so there is no second implementation to drift.
export async function exportBomCsv(projectId: string, t: ReturnType<typeof useText>,output=projectId): Promise<string> {
  const response = await fetch(`/api/v1/projects/${projectId}/export/bom`);
  if (!response.ok) {
    throw new Error(t(`BOM CSV を書き出せませんでした（HTTP ${response.status}）`, `Could not export the BOM CSV (HTTP ${response.status})`));
  }
  const text = await response.text();
  downloadText(text, `${output}-bom.csv`, 'text/csv;charset=utf-8');
  return t(`${output}-bom.csv を書き出しました。`, `Exported ${output}-bom.csv.`);
}

export async function exportNetlist(projectId: string, t: ReturnType<typeof useText>): Promise<string> {
  const response = await fetch(`/api/v1/projects/${projectId}/export/netlist`);
  if (!response.ok) {
    throw new Error(t(`ネットリストを書き出せませんでした（HTTP ${response.status}）`, `Could not export the netlist (HTTP ${response.status})`));
  }
  const text = await response.text();
  downloadText(text, `${projectId}-netlist.txt`, 'text/plain;charset=utf-8');
  return t(`${projectId}-netlist.txt を書き出しました。`, `Exported ${projectId}-netlist.txt.`);
}

export async function exportGerbers(projectId: string, t: ReturnType<typeof useText>): Promise<string> {
  const response = await fetch(`/api/v1/projects/${projectId}/export/gerber`);
  if (!response.ok) {
    const errorPayload = await response.json().catch(() => null);
    throw new Error(formatGerberExportError(errorPayload, response.status));
  }
  const payload = (await response.json()) as { files: Record<string, string> };
  const entries = Object.entries(payload.files);
  if (entries.length === 0) {
    throw new Error('Gerber ファイルが生成されませんでした。');
  }
  for (const [name, content] of entries) {
    downloadText(content, name, 'application/octet-stream');
  }
  return t(`Gerber ${entries.length} ファイルを書き出しました。`, `Gerber files exported: ${entries.length}`);
}
