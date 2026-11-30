import type { DesignCheckIssueDto } from './types';

type SeverityFilter = 'all' | 'error' | 'warning';

type Props = {
  open: boolean;
  issues: DesignCheckIssueDto[];
  counts: { errors: number; warnings: number; infos: number };
  running: boolean;
  hasRun: boolean;
  error: string | null;
  severityFilter: SeverityFilter;
  /// Index into `issues` of the row last jumped to.
  activeIndex: number | null;
  onSetSeverityFilter: (value: SeverityFilter) => void;
  onSelectIssue: (issue: DesignCheckIssueDto, index: number) => void;
  onRerun: () => void;
  onClose: () => void;
};

const SEVERITY_FILTERS: Array<{ value: SeverityFilter; label: string }> = [
  { value: 'all', label: 'All' },
  { value: 'error', label: 'Errors' },
  { value: 'warning', label: 'Warnings' },
];

/// Design-check results, floating above the bottom nav rather than in a modal
/// so the sheet stays visible while the issues are walked through.
export function DesignCheckPanel(props: Props) {
  if (!props.open) {
    return null;
  }

  const visible = props.issues
    .map((issue, index) => ({ issue, index }))
    .filter(({ issue }) => props.severityFilter === 'all' || issue.severity === props.severityFilter);

  return (
    <div className="schematic-check-panel" role="region" aria-label="Design check">
      <header className="schematic-check-header">
        <span className="schematic-check-title">Design Check</span>
        <span className="schematic-check-counts">
          <span className="schematic-check-count schematic-check-count-error">{props.counts.errors}</span>
          <span className="schematic-check-count schematic-check-count-warning">{props.counts.warnings}</span>
        </span>
        <button
          type="button"
          className="schematic-check-rerun"
          onClick={props.onRerun}
          disabled={props.running}
        >
          {props.running ? '実行中…' : '再実行'}
        </button>
        <button
          type="button"
          className="schematic-check-close"
          onClick={props.onClose}
          aria-label="Close design check"
        >
          ✕
        </button>
      </header>

      <div className="schematic-check-filters" role="group" aria-label="Severity filter">
        {SEVERITY_FILTERS.map((filter) => (
          <button
            key={filter.value}
            type="button"
            className={`schematic-check-filter ${
              props.severityFilter === filter.value ? 'schematic-check-filter-active' : ''
            }`}
            onClick={() => props.onSetSeverityFilter(filter.value)}
          >
            {filter.label}
          </button>
        ))}
      </div>

      {props.error ? (
        <p className="schematic-check-error">{props.error}</p>
      ) : visible.length === 0 ? (
        <p className="schematic-check-clean">
          {!props.hasRun ? '未実行' : props.issues.length === 0 ? 'No issues found' : 'Nothing at this severity'}
        </p>
      ) : (
        <div className="schematic-check-list">
          {visible.map(({ issue, index }) => (
            <button
              key={`${issue.code}-${index}`}
              type="button"
              className={`schematic-check-item schematic-check-item-${issue.severity} ${
                props.activeIndex === index ? 'schematic-check-item-active' : ''
              }`}
              onClick={() => props.onSelectIssue(issue, index)}
              title={issue.hint ?? undefined}
            >
              <span className="schematic-check-item-code">{issue.code.replace(/^(ERC|DRC|HIER)_/, '')}</span>
              <span className="schematic-check-item-message">{issue.message}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
