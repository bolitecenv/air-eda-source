type GerberExportIssue = {
  code?: unknown;
  message?: unknown;
};

type GerberExportError = {
  error?: unknown;
  issues?: GerberExportIssue[];
};

export function formatGerberExportError(payload: unknown, status: number): string {
  const errorPayload = payload as GerberExportError | null;
  const message = typeof errorPayload?.error === 'string' ? errorPayload.error : `${status}`;
  const groups = new Map<string, { count: number; detail: string }>();
  for (const issue of Array.isArray(errorPayload?.issues) ? errorPayload.issues : []) {
    const code = typeof issue.code === 'string' ? issue.code : 'API_ERROR';
    const detail = typeof issue.message === 'string' ? issue.message : '';
    const current = groups.get(code);
    groups.set(code, { count: (current?.count ?? 0) + 1, detail: current?.detail ?? detail });
  }
  const issues = [...groups.entries()]
    .map(([code, group]) => group.count > 1
      ? `${code} ×${group.count}`
      : group.detail ? `${code}: ${group.detail}` : code)
    .join('; ');
  return issues ? `${message} — ${issues}` : message;
}
