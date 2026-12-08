import { describe, expect, it } from 'vitest';
import { formatGerberExportError } from './gerberExport';

describe('formatGerberExportError', () => {
  it('preserves the fabrication gate and its missing evidence', () => {
    expect(formatGerberExportError({
      error: 'fabrication export blocked by board design-check errors',
      issues: [{
        code: 'MFG_CRITICAL_PART_UNVERIFIED',
        message: 'U1 is not verified: document_revision is missing (requires recorded); pin_verification is pending (requires verified)',
      }],
    }, 422)).toBe(
      'fabrication export blocked by board design-check errors — ' +
      'MFG_CRITICAL_PART_UNVERIFIED: U1 is not verified: document_revision is missing (requires recorded); pin_verification is pending (requires verified)',
    );
  });

  it('falls back to the HTTP status for a non-JSON response', () => {
    expect(formatGerberExportError(null, 500)).toBe('500');
  });

  it('collapses repeated unrouted issues into a code count', () => {
    expect(formatGerberExportError({
      error: 'fabrication export blocked by board design-check errors',
      issues: [
        { code: 'BOARD_NET_UNROUTED', message: 'Net A is not fully routed' },
        { code: 'BOARD_NET_UNROUTED', message: 'Net B is not fully routed' },
      ],
    }, 422)).toBe(
      'fabrication export blocked by board design-check errors — BOARD_NET_UNROUTED ×2',
    );
  });
});
