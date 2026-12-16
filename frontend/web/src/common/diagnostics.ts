import type { Language } from './messages';
import { hasText, localText } from './catalog';
import { diagnosticPatterns, schematicChecks } from './diagnosticCatalog';

type Issue = { code: string; message: string; hint?: string | null };
const byCode = new Map<string, { parts: string[]; key: string }[]>();
for (const [code, source, key] of diagnosticPatterns) {
  const patterns = byCode.get(code) ?? [];
  patterns.push({ parts: source.split('{}'), key });
  byCode.set(code, patterns);
}

// Match fixed separators in a single forward pass. Inputs include arbitrary
// net names and user IDs. Never interpret them as regex or replacement syntax.
function capture(parts: string[], text: string) {
  if (parts.length === 1) return text === parts[0] ? [] : undefined;
  if (!text.startsWith(parts[0])) return;
  let start = parts[0].length;
  const args: string[] = [];
  for (let i = 1; i < parts.length; i++) {
    const sep = parts[i];
    const end = i === parts.length - 1 ? text.length - sep.length : text.indexOf(sep, start);
    if (end <= start || !text.startsWith(sep, end)) return;
    args.push(text.slice(start, end));
    start = end + sep.length;
  }
  return args;
}

// Translate only fields defined by the rule. A net named "Warning" or
// "front_copper" must stay exactly as designed.
function translatePattern(language: Language, code: string, raw: string) {
  const rules = byCode.get(code);
  if (!rules) return;
  for (const { parts, key } of rules) {
    const args = capture(parts, raw);
    if (!args) continue;
    const term = (i: number) => {
      args[i] = hasText('term.' + args[i]) ? localText(language, 'term.' + args[i]) : args[i];
    };
    if (parts[0] === '' && parts[1] === ': ' && code.startsWith('DFM_')) {
      term(0);
      if (parts[2]?.includes('calibrated')) term(2);
    }
    if (code === 'DFM_VIA_IN_PAD_PROCESS' && args.length === 1) term(0);
    if (code === 'BOARD_COMPONENT_HEIGHT' || code === 'BOARD_SILK_MASK_CLEARANCE') term(2);
    if (code === 'BOARD_COMPONENT_HEIGHT_UNVERIFIED') {
      term(3);
      term(args.length - 1);
    }
    if (code === 'BOARD_VIA_SIZE_RULE') {
      term(1);
      term(3);
    }
    if (code === 'PCBA_POLARIZED_ORIENTATION_UNVERIFIED') {
      term(2);
      term(4);
    }
    if (code === 'PCBA_TOMBSTONE_THERMAL_IMBALANCE') {
      term(1);
      term(2);
    }
    if (code === 'PCBA_FINE_PITCH_FIDUCIAL' || code === 'PCBA_FIDUCIAL_SPAN') term(0);
    if (code === 'MFG_HDI_VIA_PROCESS') {
      args[1] = args[1].replace(
        /(L\d+-L\d+) (\d+) \((\d+) filled\+capped(?:; ([.\d]+) mm deep, aspect ([.\d]+):1)?\)/g,
        (_, span, total, filled, depth, ratio) =>
          localText(language, depth ? 'ui.stackDepth' : 'ui.stack', span, total, filled, depth, ratio),
      );
    }
    if (code === 'BOARD_HOLE_CLEARANCE') {
      term(0);
      term(3);
    }
    return localText(language, key).replace(/\$(\d+)/g, (_, index) => args[Number(index) - 1]);
  }
}

export function diagnosticMessage(issue: Issue, language: Language) {
  if (issue.code === 'BOARD_COLOR_SILK') {
    const rule = issue.message.match(/^Color silkscreen: (layers|mask|finish|copper|invalid)$/);
    if (rule) return localText(language, `silk.${rule[1]}`);
  }
  return language !== 'en'
    ? (translatePattern(language, issue.code, issue.message) ?? issue.message)
    : issue.message;
}
export function diagnosticHint(issue: Issue, language: Language, advice?: string) {
  if (language === 'en') return issue.hint || advice;
  if (issue.hint?.startsWith('Optional layout/assembly review.')) return localText(language, 'advice.0');
  if (issue.hint?.startsWith('Confirm copper filling, planarization')) return localText(language, 'advice.1');
  if (issue.hint?.startsWith('Confirm epoxy filling')) return localText(language, 'advice.2');
  if (issue.code === 'MFG_HDI_VIA_PROCESS') return localText(language, 'advice.3');
  return (
    (issue.hint && translatePattern(language, issue.code, issue.hint)) ||
    (schematicChecks.has(issue.code) && localText(language, 'hint.' + issue.code)) ||
    advice ||
    issue.hint ||
    undefined
  );
}
export function schematicCheckLabel(code: string, language: Language) {
  return schematicChecks.has(code)
    ? localText(language, 'check.' + code)
    : code.replace(/^(ERC|DRC|HIER|SCH)_/, '').replace(/_/g, ' ');
}
export function diagnosticSeverity(value: string | undefined, language: Language) {
  if (!value) return '';
  if (language === 'en') return value;
  return value === 'error'
    ? localText(language, 'ui.severityError')
    : value === 'warning'
      ? localText(language, 'ui.severityWarning')
      : value === 'info'
        ? localText(language, 'ui.severityInfo')
        : value;
}
