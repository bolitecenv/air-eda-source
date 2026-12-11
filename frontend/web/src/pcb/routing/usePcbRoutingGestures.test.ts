import { describe, expect, it } from 'vitest';
import { dragValidationRefusal } from './usePcbRoutingGestures';

describe('dragValidationRefusal', () => {
  const basePreview = {
    candidate_id: 'cand-1',
    safe_to_apply: false,
    regression_issue_count: 1,
    new_issue_count: 1,
  };

  it('surfaces spacing refusal code and message when present', () => {
    const msg = dragValidationRefusal({
      preview: {
        ...basePreview,
        regression_issues: [
          { code: 'DFM_TRACE_SPACING', message: 'Trace edge spacing: 0.0500 mm; required >= 0.2000 mm' },
        ],
      },
      traces: [],
    });
    expect(msg).toContain('DFM_TRACE_SPACING');
    expect(msg).toContain('0.0500 mm');
  });

  it('maps short segment and acute corner codes to specific Japanese reasons', () => {
    expect(
      dragValidationRefusal({
        preview: { ...basePreview, regression_issues: [{ code: 'DFM_SHORT_SEGMENT' }] },
        traces: [],
      }),
    ).toContain('0.3 mm 未満');
    expect(
      dragValidationRefusal({
        preview: { ...basePreview, regression_issues: [{ code: 'DFM_ACUTE_CORNER' }] },
        traces: [],
      }),
    ).toContain('鋭角');
  });

  it('falls back to generic message when no regression issue details exist', () => {
    expect(dragValidationRefusal({ preview: basePreview, traces: [] })).toBe(
      '接続またはクリアランスを維持できません',
    );
  });
});
