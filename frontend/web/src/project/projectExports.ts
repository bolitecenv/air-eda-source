import type { useText } from '../common/language';
import { downloadText } from '../common/downloadFiles';
import { formatGerberExportError } from '../common/gerberExport';

// The backend builds the BOM (same grouping the CLI/MCP see) — the browser
// just downloads it, so there is no second implementation to drift.
export async function exportBomCsv(projectId: string, t: ReturnType<typeof useText>,output=projectId): Promise<string> {
  const response = await fetch(`/api/v1/projects/${projectId}/export/bom`);
  if (!response.ok) {
    throw new Error(t('ui.could_not_export_the_bom_csv_http', response.status));
  }
  const text = await response.text();
  downloadText(text, `${output}-bom.csv`, 'text/csv;charset=utf-8');
  return t('ui.exported_0_bom_csv', output);
}

export async function exportNetlist(projectId: string, t: ReturnType<typeof useText>): Promise<string> {
  const response = await fetch(`/api/v1/projects/${projectId}/export/netlist`);
  if (!response.ok) {
    throw new Error(t('ui.could_not_export_the_netlist_http_0', response.status));
  }
  const text = await response.text();
  downloadText(text, `${projectId}-netlist.txt`, 'text/plain;charset=utf-8');
  return t('ui.exported_0_netlist_txt', projectId);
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
  return t('ui.gerber_files_exported_0', entries.length);
}
