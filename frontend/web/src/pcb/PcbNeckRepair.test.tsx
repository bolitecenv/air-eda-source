import { describe, expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { canReviewNeckPlan, PcbNeckRepair } from './PcbNeckRepair';
import type { DrcIssue } from './types';

const warning: DrcIssue = {
  code: 'DFM_VIA_IN_PAD_PROCESS', severity: 'warning', message: 'process pending',
  detail: { requirements: [{ field: 'via_in_pad_process', actual_value: 'contained', required_value: 'filled' }] },
};
const preview = {
  candidate_id: 'candidate', would_apply: true, safe_to_apply: false,
  before_issue_counts: { DFM_POUR_NECK: 8 }, after_issue_counts: {},
  new_issue_count: 1, new_issues: [warning],
};

describe('copper neck repair', () => {
  it('offers preview only for a failing board', () => {
    const props = { busy: null, plan: null, error: '', run: async () => {}, reset: () => {} };
    const render = (count: number) => renderToStaticMarkup(
      <PcbNeckRepair count={count} repair={props} rerun={() => {}} />);
    expect(render(0)).toBe('');
    expect(render(8)).toContain('銅箔のくびれを自動修正');
  });

  it('allows explicit review for contained holes but starts with apply disabled', () => {
    expect(canReviewNeckPlan(preview)).toBe(true);
    const plan = { preview, trace_ids: [], via_ids: [] };
    const repair = { busy: null, plan, error: '', run: async () => {}, reset: () => {} };
    const html = renderToStaticMarkup(<PcbNeckRepair count={8} repair={repair} rerun={() => {}} />);
    expect(html).toContain('process pending');
    expect(html).toMatch(/disabled="">適用して再検査/);
  });

  it('rejects stale, incomplete, unchecked or unsafe repairs', () => {
    expect(canReviewNeckPlan({ ...preview, would_apply: false })).toBe(false);
    expect(canReviewNeckPlan({ ...preview, new_issue_count: 2 })).toBe(false);
    expect(canReviewNeckPlan({ ...preview, after_issue_counts: { DFM_POUR_NECK: 1 } })).toBe(false);
    expect(canReviewNeckPlan({ ...preview, after_issue_counts: { DFM_POUR_NECK_UNCHECKED: 1 } })).toBe(false);
    expect(canReviewNeckPlan({ ...preview, new_issues: [{ ...warning, detail: null }] })).toBe(false);
    expect(canReviewNeckPlan({ ...preview, new_issues: [{ ...warning, severity: 'error' }] })).toBe(false);
  });
});
