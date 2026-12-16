import { useText } from '../common/language';
import { useCallback, useMemo, useState } from 'react';
import type { DesignCheckIssueDto } from './types';

type DesignCheckResponse = {
  report: {
    issues: DesignCheckIssueDto[];
  };
};

/// Runs the schematic design check. The rules live in the backend, over the
/// sheet it stores, so the editor and any agent driving the project through
/// MCP are judged by exactly the same checker.
export function useDesignCheck(projectId: string | null) {
  const uiText = useText();
  const [issues, setIssues] = useState<DesignCheckIssueDto[]>([]);
  const [running, setRunning] = useState(false);
  const [hasRun, setHasRun] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = useCallback(async () => {
    if (!projectId) {
      return;
    }
    setRunning(true);
    setError(null);
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/schematic/design-check`);
      if (!response.ok) {
        throw new Error(`${response.status}`);
      }
      const data = (await response.json()) as DesignCheckResponse;
      setIssues(data.report.issues);
      setHasRun(true);
    } catch {
      setIssues([]);
      setError(uiText('デザインチェックを実行できませんでした（バックエンド未接続）', 'Could not run design checks. Check the server connection.'));
    } finally {
      setRunning(false);
    }
  }, [projectId, uiText]);

  const counts = useMemo(() => {
    let errors = 0;
    let warnings = 0;
    for (const issue of issues) {
      if (issue.severity === 'error') {
        errors += 1;
      } else if (issue.severity === 'warning') {
        warnings += 1;
      }
    }
    return { errors, warnings, infos: issues.length - errors - warnings };
  }, [issues]);

  return { issues, counts, running, hasRun, error, run };
}
