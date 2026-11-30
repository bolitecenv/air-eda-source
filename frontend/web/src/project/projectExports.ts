import { formatGerberExportError } from '../common/gerberExport';

function downloadTextFile(filename: string, content: string, mime: string) {
  const blob = new Blob([content], { type: mime });
  const url = window.URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  window.URL.revokeObjectURL(url);
}

// The backend builds the BOM (same grouping the CLI/MCP see) — the browser
// just downloads it, so there is no second implementation to drift.
export async function exportBomCsv(projectId: string): Promise<string> {
  const response = await fetch(`/api/v1/projects/${projectId}/export/bom`);
  if (!response.ok) {
    throw new Error(`BOM CSV を書き出せませんでした（HTTP ${response.status}）`);
  }
  const text = await response.text();
  downloadTextFile(`${projectId}-bom.csv`, text, 'text/csv;charset=utf-8');
  return `${projectId}-bom.csv を書き出しました。`;
}

export async function exportNetlist(projectId: string): Promise<string> {
  const response = await fetch(`/api/v1/projects/${projectId}/export/netlist`);
  if (!response.ok) {
    throw new Error(`ネットリストを書き出せませんでした（HTTP ${response.status}）`);
  }
  const text = await response.text();
  downloadTextFile(`${projectId}-netlist.txt`, text, 'text/plain;charset=utf-8');
  return `${projectId}-netlist.txt を書き出しました。`;
}

export async function exportGerbers(projectId: string): Promise<string> {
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
    downloadTextFile(name, content, 'application/octet-stream');
  }
  return `Gerber ${entries.length} ファイルを書き出しました。`;
}
