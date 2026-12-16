import { useEffect, useRef, useState } from 'react';
import { groupDrcIssues } from './drcCheckModel';
import { useLanguage, useText } from '../common/language';
import type { BoardDto } from './boardSync';
import type { DrcIssue } from './types';

type Preview = {
  candidate_id: string;
  would_apply: boolean;
  safe_to_apply: boolean;
  before_issue_counts: Record<string, number>;
  after_issue_counts: Record<string, number>;
  new_issue_count: number;
  new_issues: DrcIssue[];
};
type Plan = { preview: Preview; trace_ids: string[]; via_ids: string[] };

// This is a manual review path. Never waive an error or an uninspected warning.
export function canReviewNeckPlan(p: Preview) {
  return !!p.candidate_id && p.would_apply && p.before_issue_counts.DFM_POUR_NECK > 0
    && !p.after_issue_counts.DFM_POUR_NECK && !p.after_issue_counts.DFM_POUR_NECK_UNCHECKED
    && (p.safe_to_apply || (p.new_issue_count > 0 && p.new_issue_count === p.new_issues.length
      && p.new_issues.every(i => i.severity === 'info' ||
        (i.severity === 'warning' && i.code === 'DFM_VIA_IN_PAD_PROCESS' &&
          i.detail?.requirements?.some(r => r.field === 'via_in_pad_process' && r.actual_value === 'contained')))));
}

async function post<T>(url: string, body: object): Promise<T> {
  const response = await fetch(url, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  if (!response.ok) {
    const reason = await response.text();
    let message = reason;
    try { message = JSON.parse(reason).error ?? reason; } catch { /* plain text */ }
    throw new Error(message || String(response.status));
  }
  return response.json();
}

export function useNeckRepair(projectId: string, revision: number,
  persist: () => Promise<BoardDto>, apply: (board: BoardDto, status: string) => void) {
  const t = useText();
  const [plan, setPlan] = useState<Plan | null>(null);
  const [error, setError] = useState('');
  const [busy, setBusy] = useState<'preview' | 'apply' | null>(null);
  const generation = useRef(0);
  const reset = () => { generation.current++; setPlan(null); setBusy(null); setError(''); };
  useEffect(() => {
    reset();
    return () => { generation.current++; };
  }, [projectId, revision]);

  async function run(rerun?: () => void) {
    if (busy || !projectId || (rerun && (!plan || !canReviewNeckPlan(plan.preview)))) return;
    const token = ++generation.current;
    const base = '/api/v1/projects/' + encodeURIComponent(projectId) + '/board';
    setBusy(rerun ? 'apply' : 'preview');
    setError('');
    try {
      await persist();
      if (generation.current !== token) return;
      if (rerun && plan) {
        const id = encodeURIComponent(plan.preview.candidate_id);
        const result = await post<{result: {project: {board: BoardDto}}}>(base + '/candidates/' + id + '/apply', {});
        if (generation.current !== token) return;
        setPlan(null);
        apply(result.result.project.board, t('ui.copper_neck_repair_applied'));
        rerun();
      } else {
        const result = await post<Plan>(base + '/pour/neck-repair-preview', { max_via_travel_mm: 0.08 });
        if (generation.current === token) setPlan(result);
      }
    } catch (e) {
      if (generation.current === token) {
        setPlan(null);
        setError((e as Error).message);
      }
    } finally {
      if (generation.current === token) setBusy(null);
    }
  }
  return { plan, busy, error, run, reset };
}

export function PcbNeckRepair({ repair, count, rerun }: {
  repair: ReturnType<typeof useNeckRepair>; count: number; rerun: () => void;
}) {
  const t = useText();
  const language = useLanguage();
  const { plan, error, busy, reset, run } = repair;
  const [reviewed, setReviewed] = useState<Plan | null>(null);
  const p = plan?.preview;
  if (!count && !busy && !plan) return null;
  return <section className="pcb-neck-repair" aria-live="polite">
    {busy ? <span>{busy === 'apply' ? t('ui.applying') :
      t('ui.checking_copper_width_and_connectivity_this_may')}</span>
      : plan && p ? <>
        <strong>{t('ui.copper_necks')} {p.before_issue_counts.DFM_POUR_NECK} → {p.after_issue_counts.DFM_POUR_NECK ?? 0}</strong>
        <span>{t('ui.changed_or_added_traces')} {plan.trace_ids.length} · {t('ui.moved_vias')} {plan.via_ids.length}</span>
        {groupDrcIssues(p.new_issues, language).map(group => <details key={group.key}>
          <summary>{group.label} · {group.issues.length}</summary>
          {group.issues.map((i, index) => <p key={index}>
            <strong>{i.location?.via_id ?? i.location?.trace_id ?? i.code}</strong> · {i.message}
          </p>)}
        </details>)}
        {!canReviewNeckPlan(p) ? <strong>{t('ui.cannot_apply_this_candidate_safely')}</strong> :
          !p.safe_to_apply && <label><input type="checkbox" checked={reviewed === plan}
            onChange={e => setReviewed(e.target.checked ? plan : null)} />
            {t('ui.i_reviewed_the_changes_apply_manually_without')}</label>}
        <div>
          <button type="button" disabled={!canReviewNeckPlan(p) || (!p.safe_to_apply && reviewed !== plan)}
            onClick={() => void run(rerun)}>{t('ui.apply_and_rerun_drc')}</button>
          <button type="button" onClick={reset}>{t('ui.discard')}</button>
        </div>
      </> : <>
        <div><button type="button" onClick={() => void run()}>{t('ui.auto_repair_copper_necks')} ({count})</button></div>
        <span>{t('ui.preview_before_applying_via_travel_limited_to')}</span>
        {error && <span role="alert">{error}</span>}
      </>}
  </section>;
}
