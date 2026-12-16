import { diagnosticMessage } from '../common/diagnostics';
import { useLabel } from '../common/labels';
import { PcbNeckRepair, type useNeckRepair } from './PcbNeckRepair';
import { useEffect, useMemo, useState } from 'react';
import { useLanguage, useText } from '../common/language';
import { formatDrcIssueRow, groupDrcIssues, drcReviewCounts } from './drcCheckModel';
import { HelpTip } from './HelpTip';
import { extractSpatialIssueMarkers, filterPcbaIssues, type BoardIssueMarker } from './pcbaCheckModel';
import { PcbJlcDfmComparison } from './PcbJlcDfmComparison';
import { PcbPcbaCheck } from './PcbPcbaCheck';
import type { DrcIssue } from './types';

export type DrcPanelMode = 'manufacturing' | 'comparison' | 'pcba';

type Props = {
  repair: ReturnType<typeof useNeckRepair>;
  projectId: string;
  mode: DrcPanelMode;
  onModeChange: (mode: DrcPanelMode) => void;
  issues: DrcIssue[];
  hasRun: boolean;
  running: boolean;
  onRerun: () => void;
  onSelectIssue: (issue: DrcIssue) => void;
  onClose: () => void;
  showAllMarkers: boolean;
  onToggleShowAllMarkers: (show: boolean) => void;
  onDrcMarkersChange: (markers: BoardIssueMarker[]) => void;
  onPcbaMarkersChange: (markers: BoardIssueMarker[]) => void;
  activeIssue: DrcIssue | null;
};

type SeverityFilter = 'all' | 'error' | 'warning' | 'info';

function hasCoordinates(issue: DrcIssue): boolean {
  return (
    typeof issue.location?.x === 'number'
    && typeof issue.location?.y === 'number'
    && Number.isFinite(issue.location.x)
    && Number.isFinite(issue.location.y)
  );
}

function severityPillClass(severity: 'error' | 'warning' | 'info'): string {
  if (severity === 'error') return 'pcb-dfm-pill-danger';
  if (severity === 'warning') return 'pcb-dfm-pill-warning';
  return 'pcb-dfm-pill-info';
}

function PcbDrcTab({
  issues,
  hasRun,
  running,
  onSelectIssue,
  showAllMarkers,
  onToggleShowAllMarkers,
  onMarkersChange,
  activeIssue,
}: {
  issues: DrcIssue[];
  hasRun: boolean;
  running: boolean;
  onSelectIssue: (issue: DrcIssue) => void;
  showAllMarkers: boolean;
  onToggleShowAllMarkers: (show: boolean) => void;
  onMarkersChange: (markers: BoardIssueMarker[]) => void;
  activeIssue: DrcIssue | null;
}) {
  const language = useLanguage();
  const uiText = useText();
  const [severityFilter, setSeverityFilter] = useState<SeverityFilter>('all');
  const [toggled, setToggled] = useState<Set<string>>(() => new Set());

  const allGroups = useMemo(() => groupDrcIssues(issues, language), [issues, language]);
  const counts = useMemo(() => drcReviewCounts(allGroups), [allGroups]);

  const filteredIssues = useMemo(() => filterPcbaIssues(issues, severityFilter), [issues, severityFilter]);
  const groups = useMemo(() => severityFilter === 'all' ? allGroups : groupDrcIssues(filteredIssues, language),
    [allGroups, filteredIssues, language, severityFilter]);

  useEffect(() => setToggled(new Set()), [issues]);
  const collapsedCodes = useMemo(() => {
    const collapsed = new Set<string>();
    for (const g of allGroups) {
      if (g.processGroup || (g.highestSeverity === 'info' && g.issues.length > 5)) {
        collapsed.add(g.key);
      }
    }
    for (const key of toggled) {
      if (collapsed.has(key)) collapsed.delete(key);
      else collapsed.add(key);
    }
    return collapsed;
  }, [allGroups, toggled]);

  useEffect(() => {
    onMarkersChange(showAllMarkers ? extractSpatialIssueMarkers(
      groups.filter(g => !g.processGroup || !collapsedCodes.has(g.key)).flatMap(g => g.issues),
    ) : []);
  }, [groups, collapsedCodes, showAllMarkers, onMarkersChange]);

  useEffect(() => () => onMarkersChange([]), [onMarkersChange]);

  function toggleGroup(code: string) {
    setToggled((prev) => {
      const next = new Set(prev);
      if (next.has(code)) next.delete(code);
      else next.add(code);
      return next;
    });
  }

  if (!hasRun) {
    return (
      <div className="pcb-drc-body">
        <p className="pcb-drc-empty">
          {running
            ? uiText('DRC を実行しています…', 'Running DRC…')
            : uiText('DRC はまだ実行されていません', 'DRC has not been run yet')}
        </p>
      </div>
    );
  }

  return (
    <div className="pcb-jlc-comparison pcb-dfm-check pcb-pcba-panel">
      <div className="pcb-pcba-top">
        <div className="pcb-pcba-status">
          <span>
            {counts.errors === 0 && counts.warnings === 0
              ? uiText(`エラー・警告なし（参考 ${counts.info}件）`, `No errors or warnings (${counts.info} info)`)
              : uiText(
                  `エラー ${counts.errors} · 警告 ${counts.warnings} · 参考 ${counts.info}`,
                  `Errors ${counts.errors} · Warnings ${counts.warnings} · Info ${counts.info}`,
                )}
          </span>
          {issues.some(hasCoordinates) ? (
            <label className="pcb-dfm-toggle">
              <input
                type="checkbox"
                checked={showAllMarkers}
                onChange={(event) => onToggleShowAllMarkers(event.target.checked)}
              />
              {uiText('ピン表示', 'Show pins')}
            </label>
          ) : null}
        </div>

        <div className="pcb-pcba-filters" role="group" aria-label={uiText('重要度フィルタ', 'Severity filter')}>
          <button
            type="button"
            className={severityFilter === 'all' ? 'is-active' : ''}
            onClick={() => setSeverityFilter('all')}
          >
            {uiText('すべて', 'All')} {counts.errors + counts.warnings + counts.info}
          </button>
          <button
            type="button"
            className={severityFilter === 'error' ? 'is-active' : ''}
            onClick={() => setSeverityFilter((f) => (f === 'error' ? 'all' : 'error'))}
          >
            <span className="pcb-dfm-dot pcb-dfm-dot-error" /> {counts.errors}
          </button>
          <button
            type="button"
            className={severityFilter === 'warning' ? 'is-active' : ''}
            onClick={() => setSeverityFilter((f) => (f === 'warning' ? 'all' : 'warning'))}
          >
            <span className="pcb-dfm-dot pcb-dfm-dot-warning" /> {counts.warnings}
          </button>
          <button
            type="button"
            className={severityFilter === 'info' ? 'is-active' : ''}
            onClick={() => setSeverityFilter((f) => (f === 'info' ? 'all' : 'info'))}
          >
            <span className="pcb-dfm-dot pcb-dfm-dot-info" /> {counts.info}
          </button>
        </div>
      </div>

      <div className="pcb-dfm-scroll-body">
        {groups.length === 0 ? (
          <p className="pcb-drc-clean">{uiText('該当項目なし', 'No matching items')}</p>
        ) : (
          <div className="pcb-dfm-tree">
            {groups.map((group) => {
              const collapsed = collapsedCodes.has(group.key);
              return (
                <section key={group.key} className="pcb-dfm-group">
                  <div className="pcb-dfm-group-head-row">
                    <button
                      type="button"
                      className="pcb-dfm-group-head"
                      onClick={() => toggleGroup(group.key)}
                    >
                      <span className="pcb-dfm-chevron">{collapsed ? '▸' : '▾'}</span>
                      <span className="pcb-dfm-group-name">{group.label}</span>
                    </button>
                    <HelpTip text={group.hint} label={uiText(`${group.label}の説明`, `About ${group.label}`)} />
                    <button
                      type="button"
                      className="pcb-dfm-group-count-btn"
                      onClick={() => toggleGroup(group.key)}
                      aria-label={uiText(
                        `${group.label} を${collapsed ? '展開' : '折りたたみ'}`,
                        `${collapsed ? 'Expand' : 'Collapse'} ${group.label}`,
                      )}
                    >
                      <span className={`pcb-dfm-pill ${severityPillClass(group.highestSeverity)}`}>
                        {group.processGroup ? uiText(`1工程 · ${group.issues.length}箇所`, `1 process · ${group.issues.length} sites`) : group.issues.length}
                      </span>
                    </button>
                  </div>
                  {!collapsed ? (
                    <ul className="pcb-dfm-cat-list">
                      {group.issues.map((issue, idx) => {
                        const located = hasCoordinates(issue);
                        const active = activeIssue === issue;
                        const row = formatDrcIssueRow(issue, language);
                        return (
                          <li key={`${group.code}-${idx}`}>
                            <button
                              type="button"
                              className={`pcb-pcba-row ${active ? 'pcb-pcba-row-active' : ''}`}
                              onClick={() => onSelectIssue(issue)}
                              title={diagnosticMessage(issue, language)}
                            >
                              <span className={`pcb-dfm-dot pcb-dfm-dot-${issue.severity}`} />
                              <span className="pcb-pcba-target">{row.target}</span>
                              {row.sub ? <span className="pcb-pcba-sub">{row.sub}</span> : null}
                              <span className="pcb-pcba-metric">{row.metric}</span>
                              <span className="pcb-pcba-arrow">{located ? '›' : ''}</span>
                            </button>
                          </li>
                        );
                      })}
                    </ul>
                  ) : null}
                </section>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}

/// Board design-check, JLCPCB DFM & PCBA results panel.
export function PcbDrcPanel(props: Props) {
  const labelText = useLabel();
  const uiText = useText();
  const { mode, onModeChange } = props;
  const { errors, warnings } = useMemo(() => drcReviewCounts(groupDrcIssues(props.issues)), [props.issues]);
  const isCompactDrawer = mode === 'manufacturing' || mode === 'pcba';
  const title =
    mode === 'comparison'
      ? 'JLCPCB DFM Check'
      : mode === 'pcba'
        ? uiText('PCBA 実装チェック', 'PCBA Check')
        : 'Design Rule Check';

  return (
    <div
      className={`pcb-drc-popover pcb-drc-popover-dfm project-light ${isCompactDrawer ? 'pcb-drc-popover-pcba' : ''}`}
      role="region"
      aria-label={title}
    >
      <header className="pcb-drc-head">
        <span className="pcb-drc-title">{title}</span>
        {props.hasRun && mode === 'manufacturing' ? <DrcCounts errors={errors} warnings={warnings} /> : null}
        <span className="pcb-drc-head-spacer" />
        {mode === 'manufacturing' ? (
          <button type="button" className="pcb-sync-button" onClick={props.onRerun} disabled={props.running || !!props.repair.busy}>
            {props.running ? uiText('実行中…', 'Running…') : uiText('再実行', 'Rerun')}
          </button>
        ) : null}
        <button type="button" className="pcb-drc-close" onClick={props.onClose} aria-label={uiText('設計チェックパネルを閉じる', 'Close design rule check')}>
          ✕
        </button>
      </header>
      <div className="pcb-jlc-tabs" role="tablist" aria-label={uiText('検査基準', 'Check mode')}>
        <button type="button" role="tab" aria-selected={mode === 'manufacturing'} onClick={() => onModeChange('manufacturing')}>
          {uiText('製造判定 (DRC)', 'Design Rules (DRC)')}
        </button>
        <button type="button" role="tab" aria-selected={mode === 'comparison'} onClick={() => onModeChange('comparison')}>
          JLCPCB DFM
        </button>
        <button type="button" role="tab" aria-selected={mode === 'pcba'} onClick={() => onModeChange('pcba')}>
          {labelText('pCBACheck')}
        </button>
      </div>
      {mode === 'manufacturing' && !props.running && props.hasRun && (
        <PcbNeckRepair repair={props.repair} rerun={props.onRerun}
          count={props.issues.filter(i => i.code === 'DFM_POUR_NECK').length} />
      )}
      {mode === 'comparison' ? (
        <PcbJlcDfmComparison projectId={props.projectId} onSelectIssue={props.onSelectIssue} />
      ) : mode === 'pcba' ? (
        <PcbPcbaCheck
          projectId={props.projectId}
          onSelectIssue={props.onSelectIssue}
          showAllMarkers={props.showAllMarkers}
          onToggleShowAllMarkers={props.onToggleShowAllMarkers}
          onMarkersChange={props.onPcbaMarkersChange}
          activeIssue={props.activeIssue}
        />
      ) : (
        <PcbDrcTab
          issues={props.issues}
          hasRun={props.hasRun}
          running={props.running}
          onSelectIssue={props.onSelectIssue}
          showAllMarkers={props.showAllMarkers}
          onToggleShowAllMarkers={props.onToggleShowAllMarkers}
          onMarkersChange={props.onDrcMarkersChange}
          activeIssue={props.activeIssue}
        />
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
