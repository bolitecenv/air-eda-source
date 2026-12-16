import { diagnosticMessage } from '../common/diagnostics';
import { describeFailure } from '../common/messages';
import { useEffect, useMemo, useState } from 'react';
import { useLanguage, useText } from '../common/language';
import { HelpTip } from './HelpTip';
import {
  extractSpatialIssueMarkers,
  filterPcbaIssues,
  formatPcbaIssueRow,
  groupPcbaIssues,
  PCBA_PROFILES,
  type BoardIssueMarker,
  type PcbaCheckReport,
  type PcbaProfile,
  type ResolveOrientationsResponse,
} from './pcbaCheckModel';
import type { DrcIssue } from './types';

type Props = {
  projectId: string;
  onSelectIssue: (issue: DrcIssue) => void;
  showAllMarkers: boolean;
  onToggleShowAllMarkers: (show: boolean) => void;
  onMarkersChange: (markers: BoardIssueMarker[]) => void;
  activeIssue: DrcIssue | null;
};

type SeverityFilter = 'all' | 'error' | 'warning' | 'info';

function severityPillClass(severity: 'error' | 'warning' | 'info'): string {
  if (severity === 'error') return 'pcb-dfm-pill-danger';
  if (severity === 'warning') return 'pcb-dfm-pill-warning';
  return 'pcb-dfm-pill-info';
}

function hasCoordinates(issue: DrcIssue): boolean {
  return (
    typeof issue.location?.x === 'number'
    && typeof issue.location?.y === 'number'
    && Number.isFinite(issue.location.x)
    && Number.isFinite(issue.location.y)
  );
}

export function PcbPcbaCheck({
  projectId,
  onSelectIssue,
  showAllMarkers,
  onToggleShowAllMarkers,
  onMarkersChange,
  activeIssue,
}: Props) {
  const language = useLanguage();
  const uiText = useText();
  const [profile, setProfile] = useState<PcbaProfile>('jlcpcb_economic');
  const [report, setReport] = useState<PcbaCheckReport | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [run, setRun] = useState(0);
  const [severityFilter, setSeverityFilter] = useState<SeverityFilter>('all');
  const [resolving, setResolving] = useState(false);
  const [resolveNotice, setResolveNotice] = useState<string | null>(null);
  const [collapsedCodes, setCollapsedCodes] = useState<Set<string>>(() => new Set());

  useEffect(() => {
    const controller = new AbortController();
    setLoading(true);
    setError(null);
    void fetch(
      `/api/v1/projects/${encodeURIComponent(projectId)}/pcba-check?profile=${encodeURIComponent(profile)}`,
      { signal: controller.signal },
    )
      .then(async (response) => {
        if (!response.ok) throw new Error(`HTTP ${response.status}`);
        return (await response.json()) as PcbaCheckReport;
      })
      .then((data) => {
        if (controller.signal.aborted) return;
        setReport(data);
      })
      .catch((err: Error) => {
        if (!controller.signal.aborted) setError(err.message);
      })
      .finally(() => {
        if (!controller.signal.aborted) setLoading(false);
      });
    return () => controller.abort();
  }, [projectId, profile, run]);

  const filteredIssues = useMemo(
    () => filterPcbaIssues(report?.issues ?? [], severityFilter),
    [report, severityFilter],
  );

  const groups = useMemo(() => groupPcbaIssues(filteredIssues, language), [filteredIssues, language]);

  useEffect(() => {
    onMarkersChange(showAllMarkers ? extractSpatialIssueMarkers(filteredIssues) : []);
  }, [filteredIssues, showAllMarkers, onMarkersChange]);

  useEffect(() => () => onMarkersChange([]), [onMarkersChange]);

  async function handleResolveOrientations() {
    if (resolving) return;
    setResolving(true);
    setResolveNotice(null);
    try {
      const response = await fetch(
        `/api/v1/projects/${encodeURIComponent(projectId)}/sourcing/resolve-orientations`,
        {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ refresh: false, apply_to_reviews: true }),
        },
      );
      if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
      }
      const data = (await response.json()) as ResolveOrientationsResponse;
      const total = data.results.length;
      const failed = data.results.filter((r) => r.status === 'fetch_failed').length;
      if (failed > 0 && data.matched_count === 0) {
        setResolveNotice(
          uiText(
            `EasyEDA取得不可 (${failed}/${total}) — 規則値を適用`,
            `EasyEDA unavailable (${failed}/${total}) — using rule values`,
          ),
        );
      } else if (failed > 0) {
        setResolveNotice(
          uiText(
            `EasyEDA: ${data.matched_count}/${total}件 照合 (取得不可 ${failed})`,
            `EasyEDA: matched ${data.matched_count}/${total} (unavailable ${failed})`,
          ),
        );
      } else {
        setResolveNotice(
          uiText(
            `EasyEDA: ${data.matched_count}/${total}件 検証済みに更新`,
            `EasyEDA: verified ${data.matched_count}/${total} parts`,
          ),
        );
      }
      setRun((value) => value + 1);
    } catch (err) {
      setResolveNotice(uiText(`照合エラー: ${describeFailure('ja', err)}`, `Orientation check failed: ${describeFailure('en', err)}`));
    } finally {
      setResolving(false);
    }
  }

  function toggleGroup(code: string) {
    setCollapsedCodes((prev) => {
      const next = new Set(prev);
      if (next.has(code)) next.delete(code);
      else next.add(code);
      return next;
    });
  }

  const summary = report?.summary;

  return (
    <div className="pcb-jlc-comparison pcb-dfm-check pcb-pcba-panel">
      <div className="pcb-pcba-top">
        <div className="pcb-pcba-bar">
          <select
            className="pcb-pcba-select"
            aria-label={uiText('PCBAプロファイル', 'PCBA profile')}
            value={profile}
            onChange={(event) => setProfile(event.target.value as PcbaProfile)}
          >
            {PCBA_PROFILES.map((item) => (
              <option key={item.id} value={item.id}>
                {item.label}
              </option>
            ))}
          </select>
          {summary && summary.assembled_count > 0 ? (
            <button
              type="button"
              className="pcb-pcba-btn"
              onClick={() => {
                void handleResolveOrientations();
              }}
              disabled={resolving}
              title={uiText('EasyEDA の0度フットプリントと照合して向きを検証', 'Verify part orientations against EasyEDA 0-degree footprints')}
            >
              {resolving ? uiText('照合中…', 'Checking…') : uiText('向き照合', 'Check orientation')}
            </button>
          ) : null}
          <button
            type="button"
            className="pcb-pcba-btn pcb-pcba-btn-primary"
            onClick={() => setRun((value) => value + 1)}
            disabled={loading}
          >
            {loading ? uiText('検査中…', 'Checking…') : uiText('再実行', 'Rerun')}
          </button>
        </div>

        {summary ? (
          <div className="pcb-pcba-status">
            <span>
              {uiText(
                `実装 ${summary.assembled_count} (${summary.front_smt}/${summary.back_smt}) · ${summary.recommended_service === 'standard' ? 'Standard' : 'Economic'} · 向き ${summary.verified_orientation_count}/${summary.assembled_count} · 拡張 ${summary.extended_unique_parts}`,
                `Assembled ${summary.assembled_count} (${summary.front_smt}/${summary.back_smt}) · ${summary.recommended_service === 'standard' ? 'Standard' : 'Economic'} · Orientation ${summary.verified_orientation_count}/${summary.assembled_count} · Extended ${summary.extended_unique_parts}`,
              )}
            </span>
            <label className="pcb-dfm-toggle">
              <input
                type="checkbox"
                checked={showAllMarkers}
                onChange={(event) => onToggleShowAllMarkers(event.target.checked)}
              />
              {uiText('ピン表示', 'Show pins')}
            </label>
          </div>
        ) : null}

        {summary ? (
          <div className="pcb-pcba-filters" role="group" aria-label={uiText('重要度フィルタ', 'Severity filter')}>
            <button
              type="button"
              className={severityFilter === 'all' ? 'is-active' : ''}
              onClick={() => setSeverityFilter('all')}
            >
              {uiText('すべて', 'All')} {report?.issues.length ?? 0}
            </button>
            <button
              type="button"
              className={`is-error ${severityFilter === 'error' ? 'is-active' : ''}`}
              onClick={() => setSeverityFilter((f) => (f === 'error' ? 'all' : 'error'))}
            >
              <span className="pcb-dfm-dot pcb-dfm-dot-error" /> {summary.errors}
            </button>
            <button
              type="button"
              className={`is-warning ${severityFilter === 'warning' ? 'is-active' : ''}`}
              onClick={() => setSeverityFilter((f) => (f === 'warning' ? 'all' : 'warning'))}
            >
              <span className="pcb-dfm-dot pcb-dfm-dot-warning" /> {summary.warnings}
            </button>
            <button
              type="button"
              className={`is-info ${severityFilter === 'info' ? 'is-active' : ''}`}
              onClick={() => setSeverityFilter((f) => (f === 'info' ? 'all' : 'info'))}
            >
              <span className="pcb-dfm-dot pcb-dfm-dot-info" /> {summary.info}
            </button>
          </div>
        ) : null}

        {error ? <p className="pcb-dfm-error">{uiText(`読込エラー: ${error}`, `Load error: ${error}`)}</p> : null}
        {resolveNotice ? (
          <div className="pcb-pcba-notice">
            <span>{resolveNotice}</span>
            <button type="button" onClick={() => setResolveNotice(null)} aria-label={uiText('通知を閉じる', 'Dismiss notice')}>
              ×
            </button>
          </div>
        ) : null}
      </div>

      <div className="pcb-dfm-scroll-body">
        {loading && !report ? (
          <p className="pcb-dfm-loading">{uiText('検査中…', 'Checking…')}</p>
        ) : groups.length === 0 ? (
          <p className="pcb-drc-clean">{uiText('該当項目なし', 'No matching items')}</p>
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
                        {group.issues.length}
                      </span>
                    </button>
                  </div>
                  {!collapsed ? (
                    <ul className="pcb-dfm-cat-list">
                      {group.issues.map((issue, idx) => {
                        const located = hasCoordinates(issue);
                        const active = activeIssue === issue;
                        const row = formatPcbaIssueRow(issue, language);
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
