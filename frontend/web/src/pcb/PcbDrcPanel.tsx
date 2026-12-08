import type { DrcIssue } from './types';
import { PcbJlcDfmComparison } from './PcbJlcDfmComparison';

export type DrcPanelMode = 'manufacturing' | 'comparison';

type Props = {
  projectId: string;
  mode: DrcPanelMode;
  onModeChange: (mode: DrcPanelMode) => void;
  issues: DrcIssue[];
  hasRun: boolean;
  running: boolean;
  onRerun: () => void;
  onSelectIssue: (issue: DrcIssue) => void;
  onClose: () => void;
};

/// Board design-check & JLCPCB DFM results panel.
export function PcbDrcPanel(props: Props) {
  const { mode, onModeChange } = props;
  const errors = props.issues.filter((issue) => issue.severity === 'error').length;
  const warnings = props.issues.filter((issue) => issue.severity === 'warning').length;

  return (
    <div
      className={`pcb-drc-popover ${mode === 'comparison' ? 'pcb-drc-popover-dfm' : ''}`}
      role="region"
      aria-label={mode === 'comparison' ? 'JLCPCB DFM Check' : 'Design rule check'}
    >
      <header className="pcb-drc-head">
        <span className="pcb-drc-title">{mode === 'comparison' ? 'JLCPCB DFM Check' : 'Design Rule Check'}</span>
        {props.hasRun && mode === 'manufacturing' ? <DrcCounts errors={errors} warnings={warnings} /> : null}
        <span className="pcb-drc-head-spacer" />
        {mode === 'manufacturing' ? (
          <button type="button" className="pcb-sync-button" onClick={props.onRerun} disabled={props.running}>
            {props.running ? '実行中…' : '再実行'}
          </button>
        ) : null}
        <button type="button" className="pcb-drc-close" onClick={props.onClose} aria-label="Close design rule check">
          ✕
        </button>
      </header>
      <div className="pcb-jlc-tabs" role="tablist" aria-label="検査基準">
        <button type="button" role="tab" aria-selected={mode === 'manufacturing'} onClick={() => onModeChange('manufacturing')}>
          製造判定 (DRC)
        </button>
        <button type="button" role="tab" aria-selected={mode === 'comparison'} onClick={() => onModeChange('comparison')}>
          JLCPCB DFM Check
        </button>
      </div>
      {mode === 'comparison' ? (
        <PcbJlcDfmComparison projectId={props.projectId} onSelectIssue={props.onSelectIssue} />
      ) : !props.hasRun ? (
        <p className="pcb-drc-empty">{props.running ? 'DRC を実行しています…' : 'DRC はまだ実行されていません'}</p>
      ) : props.issues.length === 0 ? (
        <p className="pcb-drc-clean">No issues found</p>
      ) : (
        <div className="pcb-drc-list">
          {props.issues.map((issue, index) => (
            <button
              key={`${issue.code}-${index}`}
              type="button"
              className={`pcb-drc-item pcb-drc-item-${issue.severity}`}
              onClick={() => props.onSelectIssue(issue)}
            >
              <span className="pcb-drc-item-code">{issue.code.replace('DRC_', '')}</span>
              <span className="pcb-drc-item-message">{issue.message}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/// Error / warning counts, or OK when the board is clean. Shared by the panel
/// header and the toolbar button.
export function DrcCounts({ errors, warnings }: { errors: number; warnings: number }) {
  return (
    <span className="editor-toolbar-badges">
      {errors > 0 ? <span className="schematic-check-count schematic-check-count-error">{errors}</span> : null}
      {warnings > 0 ? <span className="schematic-check-count schematic-check-count-warning">{warnings}</span> : null}
      {errors === 0 && warnings === 0 ? <span className="schematic-check-count schematic-check-count-clean">OK</span> : null}
    </span>
  );
}
