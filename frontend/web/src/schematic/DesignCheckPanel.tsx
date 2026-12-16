import { diagnosticMessage, diagnosticHint, schematicCheckLabel } from '../common/diagnostics';
import { useLabel } from '../common/labels';
import { useEffect, useMemo, useState } from 'react';
import { useLanguage, useText } from '../common/language';
import { HelpTip } from '../pcb/HelpTip';
import { DrcCounts } from '../pcb/PcbDrcPanel';
import type { DesignCheckIssueDto } from './types';

type SeverityFilter = 'all' | 'error' | 'warning' | 'info';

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

type IndexedIssue = {
  issue: DesignCheckIssueDto;
  index: number;
};

type IssueGroup = {
  code: string;
  label: string;
  hint?: string;
  highestSeverity: 'error' | 'warning' | 'info';
  entries: IndexedIssue[];
};

const SEVERITY_RANK: Record<'error' | 'warning' | 'info', number> = {
  error: 0,
  warning: 1,
  info: 2,
};

function severityPillClass(severity: 'error' | 'warning' | 'info'): string {
  if (severity === 'error') return 'pcb-dfm-pill-danger';
  if (severity === 'warning') return 'pcb-dfm-pill-warning';
  return 'pcb-dfm-pill-info';
}

function hasJumpTarget(issue: DesignCheckIssueDto): boolean {
  const loc = issue.location;
  if (!loc) return false;
  return Boolean(
    loc.net_line_key
    || loc.component_id
    || (typeof loc.x === 'number' && typeof loc.y === 'number'),
  );
}

/// Design-check results drawer docked on the right edge, matching the PCB DRC panel.
export function DesignCheckPanel(props: Props) {
  const labelText = useLabel();
  const uiText = useText();
  const language = useLanguage();
  const [collapsedCodes, setCollapsedCodes] = useState<Set<string>>(() => new Set());

  const groups = useMemo<IssueGroup[]>(() => {
    const visible = props.issues
      .map((issue, index) => ({ issue, index }))
      .filter(({ issue }) => props.severityFilter === 'all' || issue.severity === props.severityFilter);

    const byCode = new Map<string, IssueGroup>();
    for (const entry of visible) {
      const { issue } = entry;
      const existing = byCode.get(issue.code);
      if (existing) {
        existing.entries.push(entry);
        if (SEVERITY_RANK[issue.severity] < SEVERITY_RANK[existing.highestSeverity]) {
          existing.highestSeverity = issue.severity;
        }
        if (!existing.hint && issue.hint) {
          existing.hint = diagnosticHint(issue, language);
        }
      } else {
        byCode.set(issue.code, {
          code: issue.code,
          label: schematicCheckLabel(issue.code, language),
          hint: diagnosticHint(issue, language),
          highestSeverity: issue.severity,
          entries: [entry],
        });
      }
    }

    return Array.from(byCode.values()).sort(
      (a, b) => SEVERITY_RANK[a.highestSeverity] - SEVERITY_RANK[b.highestSeverity] || a.code.localeCompare(b.code),
    );
  }, [props.issues, props.severityFilter, language]);

  useEffect(() => {
    const collapsed = new Set<string>();
    const severities = new Map<string, { severity: 'error' | 'warning' | 'info'; count: number }>();
    for (const issue of props.issues) {
      const prev = severities.get(issue.code);
      if (!prev) {
        severities.set(issue.code, { severity: issue.severity, count: 1 });
      } else {
        prev.count += 1;
        if (SEVERITY_RANK[issue.severity] < SEVERITY_RANK[prev.severity]) {
          prev.severity = issue.severity;
        }
      }
    }
    for (const [code, meta] of severities.entries()) {
      if (meta.severity === 'info' && meta.count > 5) {
        collapsed.add(code);
      }
    }
    setCollapsedCodes(collapsed);
  }, [props.issues]);

  if (!props.open) {
    return null;
  }

  function toggleGroup(code: string) {
    setCollapsedCodes((prev) => {
      const next = new Set(prev);
      if (next.has(code)) next.delete(code);
      else next.add(code);
      return next;
    });
  }

  const { errors, warnings, infos } = props.counts;

  return (
    <div
      className="pcb-drc-popover pcb-drc-popover-dfm pcb-drc-popover-pcba project-light schematic-drc-panel"
      role="region"
      aria-label={labelText('checkDesign')}
    >
      <header className="pcb-drc-head">
        <span className="pcb-drc-title">{labelText('designCheck')}</span>
        {props.hasRun ? <DrcCounts errors={errors} warnings={warnings} /> : null}
        <span className="pcb-drc-head-spacer" />
        <button
          type="button"
          className="pcb-sync-button"
          onClick={props.onRerun}
          disabled={props.running}
        >
          {props.running ? uiText('実行中…', 'Running…') : uiText('再実行', 'Rerun')}
        </button>
        <button
          type="button"
          className="pcb-drc-close"
          onClick={props.onClose}
          aria-label={uiText('設計チェックパネルを閉じる', 'Close design check')}
        >
          ✕
        </button>
      </header>

      {!props.hasRun && !props.error ? (
        <div className="pcb-drc-body">
          <p className="pcb-drc-empty">
            {props.running
              ? uiText('デザインチェックを実行しています…', 'Running design check…')
              : uiText('デザインチェックはまだ実行されていません', 'Design check has not been run yet')}
          </p>
        </div>
      ) : (
        <div className="pcb-jlc-comparison pcb-dfm-check pcb-pcba-panel">
          <div className="pcb-pcba-top">
            <div className="pcb-pcba-status">
              <span>
                {errors === 0 && warnings === 0
                  ? uiText(`エラー・警告なし（参考 ${infos}件）`, `No errors or warnings (${infos} info)`)
                  : uiText(
                      `エラー ${errors} · 警告 ${warnings} · 参考 ${infos}`,
                      `Errors ${errors} · Warnings ${warnings} · Info ${infos}`,
                    )}
              </span>
            </div>

            <div className="pcb-pcba-filters" role="group" aria-label={uiText('重要度フィルタ', 'Severity filter')}>
              <button
                type="button"
                className={props.severityFilter === 'all' ? 'is-active' : ''}
                onClick={() => props.onSetSeverityFilter('all')}
              >
                {uiText('すべて', 'All')} {props.issues.length}
              </button>
              <button
                type="button"
                className={props.severityFilter === 'error' ? 'is-active' : ''}
                onClick={() => props.onSetSeverityFilter(props.severityFilter === 'error' ? 'all' : 'error')}
              >
                <span className="pcb-dfm-dot pcb-dfm-dot-error" /> {errors}
              </button>
              <button
                type="button"
                className={props.severityFilter === 'warning' ? 'is-active' : ''}
                onClick={() => props.onSetSeverityFilter(props.severityFilter === 'warning' ? 'all' : 'warning')}
              >
                <span className="pcb-dfm-dot pcb-dfm-dot-warning" /> {warnings}
              </button>
              <button
                type="button"
                className={props.severityFilter === 'info' ? 'is-active' : ''}
                onClick={() => props.onSetSeverityFilter(props.severityFilter === 'info' ? 'all' : 'info')}
              >
                <span className="pcb-dfm-dot pcb-dfm-dot-info" /> {infos}
              </button>
            </div>
          </div>

          <div className="pcb-dfm-scroll-body">
            {props.error ? (
              <p className="pcb-dfm-error">{props.error}</p>
            ) : groups.length === 0 ? (
              <p className="pcb-drc-clean">
                {props.issues.length === 0
                  ? uiText('問題は検出されませんでした', 'No issues found')
                  : uiText('該当項目なし', 'No matching items')}
              </p>
            ) : (
              <div className="pcb-dfm-tree">
                {groups.map((group) => {
                  const collapsed = collapsedCodes.has(group.code);
                  return (
                    <section key={group.code} className="pcb-dfm-group">
                      <div className="pcb-dfm-group-head-row">
                        <button
                          type="button"
                          className="pcb-dfm-group-head"
                          title={group.code}
                          onClick={() => toggleGroup(group.code)}
                        >
                          <span className="pcb-dfm-chevron">{collapsed ? '▸' : '▾'}</span>
                          <span className="pcb-dfm-group-name">{group.label}</span>
                        </button>
                        <HelpTip text={group.hint} label={uiText(`${group.label}の説明`, `About ${group.label}`)} />
                        <button
                          type="button"
                          className="pcb-dfm-group-count-btn"
                          onClick={() => toggleGroup(group.code)}
                          aria-label={uiText(
                            `${group.label} を${collapsed ? '展開' : '折りたたみ'}`,
                            `${collapsed ? 'Expand' : 'Collapse'} ${group.label}`,
                          )}
                        >
                          <span className={`pcb-dfm-pill ${severityPillClass(group.highestSeverity)}`}>
                            {group.entries.length}
                          </span>
                        </button>
                      </div>
                      {!collapsed ? (
                        <ul className="pcb-dfm-cat-list">
                          {group.entries.map(({ issue, index }) => {
                            const active = props.activeIndex === index;
                            const target = issue.location?.pin ?? issue.location?.component_id;
                            const jumpable = hasJumpTarget(issue);
                            return (
                              <li key={`${group.code}-${index}`}>
                                <button
                                  type="button"
                                  className={`pcb-pcba-row schematic-drc-row ${active ? 'pcb-pcba-row-active' : ''}`}
                                  onClick={() => props.onSelectIssue(issue, index)}
                                  title={diagnosticHint(issue, language) ?? diagnosticMessage(issue, language)}
                                >
                                  <span className={`pcb-dfm-dot pcb-dfm-dot-${issue.severity}`} />
                                  {target ? <span className="pcb-pcba-target">{target}</span> : null}
                                  <span className="schematic-drc-message">{diagnosticMessage(issue, language)}</span>
                                  <span className="pcb-pcba-arrow">{jumpable ? '›' : ''}</span>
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
      )}
    </div>
  );
}
