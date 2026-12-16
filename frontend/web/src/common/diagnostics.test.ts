import { describe, it, expect } from 'vitest';
import { localText } from './catalog';
import { diagnosticPatterns, schematicChecks } from './diagnosticCatalog';
import { diagnosticHint, diagnosticMessage, schematicCheckLabel } from './diagnostics';
import { pcbaCodeMeta } from '../pcb/pcbaCheckModel';
import { drcCodeMeta, formatDrcIssueRow, groupDrcIssues } from '../pcb/drcCheckModel';

describe('diagnostic localization', () => {
  it.each(['ja', 'zh-CN', 'zh-TW'] as const)('retains all substitution values in %s', (locale) => {
    for (const [code, source, key] of diagnosticPatterns) {
      let n = 0;
      const message = source.replace(/\{\}/g, () => `X${++n}_`);
      const issue = { code, message };
      expect(localText('en', key).replace(/\$\d+/g, '{}')).toBe(source);
      const localized = diagnosticMessage(issue, locale);
      expect(localized, source).not.toBe(message);
      expect(localized, source).not.toContain('undefined');
      for (let k = 1; k <= n; k++) expect(localized, source).toContain(`X${k}_`);
      expect(diagnosticMessage(issue, 'en')).toBe(message);
      if (/^(ERC|HIER|SCH|DRC)_/.test(code)) expect(schematicChecks.has(code)).toBe(true);
      else if (code.startsWith('PCBA_')) expect(pcbaCodeMeta(code, 'ja').label, code).toMatch(/[ぁ-んァ-ヿ一-龥]/);
      else expect(drcCodeMeta(code, 'ja').label, code).toMatch(/[ぁ-んァ-ヿ一-龥]/);
    }
  });
  it('preserves user names and leaves unknown reports unchanged', () => {
    const issue = { code: 'ERC_SINGLE_PIN_NET', message: 'Net Warning $1 信号 A connects only one pin' };
    expect(diagnosticMessage(issue, 'ja')).toContain('Warning $1 信号 A');
    expect(diagnosticMessage({ ...issue, code: 'CUSTOM' }, 'ja')).toBe(issue.message);
    expect(diagnosticMessage({ ...issue, message: 'Unknown detail' }, 'ja')).toBe('Unknown detail');
    expect(schematicCheckLabel(issue.code, 'en')).toBe('Single-pin net');
    expect(diagnosticHint(issue, 'ja')).toContain('ピン');
  });
  it('retains the measured distance and minimum without modifying issue or severity', () => {
    const issue = Object.freeze({
      code: 'BOARD_COPPER_CLEARANCE',
      severity: 'error' as const,
      message: 'Tracks of nets CLK and DATA are only 0.07 mm apart on F.Cu',
      hint: 'Increase spacing to at least 0.09 mm',
    });
    expect(diagnosticMessage(issue, 'ja')).toContain('0.07 mm');
    expect(groupDrcIssues([issue], 'ja')[0].hint).toContain('0.09 mm');
    expect(groupDrcIssues([issue], 'en')[0].issues[0]).toBe(issue);
    expect(formatDrcIssueRow(issue, 'ja').metric).toBe('0.07 mm');
  });
  it('does not imply supplier approval for a matching design process', () => {
    const issue = { code: 'DFM_VIA_IN_PAD_PROCESS', message: 'Via-in-pad geometry matches the specified process' };
    expect(diagnosticMessage(issue, 'ja')).toContain('適合');
    expect(diagnosticMessage(issue, 'ja')).not.toContain('承認');
  });
});
