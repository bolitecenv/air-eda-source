import { hasText, localText } from '../common/catalog';
import { diagnosticMessage, diagnosticHint } from '../common/diagnostics';
import type { Language } from '../common/language';
import type { DrcIssue } from './types';

export type CompactDrcRow = {
  target: string;
  sub?: string;
  metric: string;
};

export type DrcIssueGroup = {
  code: string;
  key: string;
  processGroup?: boolean;
  label: string;
  hint?: string;
  highestSeverity: 'error' | 'warning' | 'info';
  issues: DrcIssue[];
};

const SEVERITY_RANK: Record<'error' | 'warning' | 'info', number> = {
  error: 0,
  warning: 1,
  info: 2,
};

export function drcCodeMeta(code: string, language: Language = 'ja'): { label: string; description?: string } {
  if (!hasText('label.' + code)) return { label: code.replace(/^(DRC_|BOARD_|DFM_|MFG_)/, '') };
  return {
    label: localText(language, 'label.' + code),
    description: localText(language, 'description.' + code),
  };
}

function shortLayer(raw: string): string {
  switch (raw.trim()) {
    case 'front_copper':
      return 'F.Cu';
    case 'back_copper':
      return 'B.Cu';
    case 'front_silkscreen':
    case 'silkscreen':
      return 'F.SilkS';
    case 'back_silkscreen':
    case 'silkscreen_back':
      return 'B.SilkS';
    case 'front_solder_mask':
    case 'solder_mask':
      return 'F.Mask';
    case 'back_solder_mask':
    case 'solder_mask_back':
      return 'B.Mask';
    default: {
      const m = raw.trim().match(/^in(\d+)_copper$/);
      return m ? `In${m[1]}.Cu` : raw.trim();
    }
  }
}

export function readableTraceTarget(traceId: string, netName?: string): string {
  if (netName && netName.trim()) {
    return netName.trim();
  }
  const trimmed = traceId.trim();
  if (trimmed.startsWith('stitch-t-')) {
    const body = trimmed.slice('stitch-t-'.length).replace(/-\d+$/, '');
    return `${body} (stitch)`;
  }
  if (trimmed.startsWith('ar-')) {
    return trimmed.slice('ar-'.length).replace(/-\d+$/, '');
  }
  return trimmed;
}

export function formatDrcIssueRow(issue: DrcIssue, language: Language = 'ja'): CompactDrcRow {
  const msg = issue.message;
  const loc = issue.location;

  if (issue.code === 'DFM_POUR_NECK') {
    const req = issue.detail?.requirements;
    const layer = req?.find(r => r.field === 'layer')?.required_value;
    const width = Number(req?.find(r => r.field === 'copper_neck_minimum_mm')?.required_value);
    const raw = req?.find(r => r.field === 'separated_anchor_groups')?.actual_value;
    if (layer && raw && Number.isFinite(width) && width > 0) {
      try {
        const groups = JSON.parse(raw);
        if (Array.isArray(groups) && groups.length > 1) {
          return {
            target: loc?.net_name || drcCodeMeta(issue.code, language).label,
            sub: shortLayer(layer),
            metric: localText(language, 'ui.0_mm_1_groups', width, groups.length),
          };
        }
      } catch { /* Older reports may only have the original message. */ }
    }
  }

  if (issue.code === 'DFM_NON_45_SEGMENT') {
    const m = msg.match(/^Trace (\S+) on (\S+) is ([0-9.]+) degrees off/);
    if (m) {
      return {
        target: readableTraceTarget(m[1], loc?.net_name),
        sub: shortLayer(m[2]),
        metric: localText(language, 'ui.0_off', Number(m[3]).toFixed(1)),
      };
    }
  }

  if (issue.code === 'DFM_SHORT_SEGMENT') {
    const m = msg.match(/^Trace (\S+) on (\S+) is ([0-9.]+) mm long; house rule requires >= ([0-9.]+) mm/);
    if (m) {
      return {
        target: readableTraceTarget(m[1], loc?.net_name),
        sub: localText(language, 'ui.0_min_1_mm', shortLayer(m[2]), m[4]),
        metric: `${Number(m[3]).toFixed(2)} mm`,
      };
    }
  }

  if (issue.code === 'DFM_OVERLAPPING_TRACE') {
    const m = msg.match(/^Traces (\S+) and (\S+) overlap collinearly for ([0-9.]+) mm on (\S+)/);
    if (m) {
      return {
        target: readableTraceTarget(m[1], loc?.net_name),
        sub: shortLayer(m[4]),
        metric: localText(language, 'ui.0_mm_overlap', Number(m[3]).toFixed(2)),
      };
    }
  }

  if (issue.code === 'BOARD_PART_OVERLAP') {
    const m = msg.match(/^Footprints (\S+) and (\S+) overlap$/);
    if (m) {
      return { target: `${m[1]} ↔ ${m[2]}`, metric: localText(language, 'ui.overlap') };
    }
  }

  if (issue.code === 'BOARD_NET_UNROUTED') {
    return {
      target: loc?.net_name?.trim() || msg.match(/^Net (.+) is not fully routed/)?.[1] || msg.replace(/^Net\s+/i, ''),
      metric: localText(language, 'ui.unrouted'),
    };
  }

  if (issue.code === 'DFM_VIA_IN_PAD_PROCESS' && issue.detail?.collision?.other?.pad) {
    const pad = issue.detail.collision.other;
    return { target: pad.pad!, sub: loc?.via_id, metric: pad.net_name ?? diagnosticMessage(issue, language) };
  }
  const mmMatch = msg.match(/([0-9.]+)\s*mm\b/);
  const layerMatch = msg.match(/\b(front_copper|back_copper|in\d+_copper|front_silkscreen|back_silkscreen)\b/);
  const target =
    loc?.net_name?.trim()
    || loc?.part_id?.trim()
    || (loc?.trace_id ? readableTraceTarget(loc.trace_id) : undefined)
    || loc?.via_id?.trim()
    || drcCodeMeta(issue.code, language).label;

  if (mmMatch) {
    return {
      target,
      sub: layerMatch ? shortLayer(layerMatch[1]) : undefined,
      metric: `${mmMatch[1]} mm`,
    };
  }

  return {
    target,
    sub: layerMatch ? shortLayer(layerMatch[1]) : undefined,
    metric: diagnosticMessage(issue, language),
  };
}

// Keep the raw issues for markers, navigation and export. Only a matching
// manufacturing operation counts once in the editor's review queue.
function viaReview(issue: DrcIssue, language: Language) {
  if (issue.code !== 'DFM_VIA_IN_PAD_PROCESS') return;
  const req = issue.detail?.requirements ?? [];
  const descriptor = req.find(r => r.field === 'via_in_pad_process');
  const partial = descriptor?.actual_value === 'partial' || issue.message.includes('partially overlaps');
  if (partial) return { key:'partial', label:localText(language, 'ui.partial_via_overlap_at_pad_edge'),
    hint:localText(language, 'ui.review_placement_individually_process_wide_approval_does') };
  try {
    // Older local servers expose the via through the exact-site key only.
    const exact = req.find(r => r.field === 'dfm_process_approval')?.required_value;
    const via = !descriptor && exact?.startsWith('via-in-pad-v1:') ? JSON.parse(exact.slice('via-in-pad-v1:'.length))[2] : null;
    const spec = descriptor ? JSON.parse(descriptor.required_value) : null;
    const stack = spec?.stack ?? via?.stack;
    const collision = issue.detail?.collision;
    const eligible = descriptor ? descriptor.actual_value === 'contained' :
      issue.message.includes('fully inside') && stack?.filling && stack?.capping &&
      collision?.subject?.net_name && collision.subject.net_name === collision.other?.net_name;
    if (!eligible || !stack) return {key:'individual', label:localText(language, 'ui.individual_via_review')};
    const drill = spec?.drill_mm ?? via.drill / 10;
    const land = spec?.land_mm ?? via.diameter / 10;
    const laser = stack.kind === 'micro';
    const process = laser ? (localText(language, 'ui.copper_fill_and_planarization'))
      : (localText(language, 'ui.epoxy_fill_and_copper_cap'));
    const has = (field: string) => req.some(r => r.field === field && r.actual_value);
    const status = spec?.planned && issue.severity === 'info' ? (localText(language, 'ui.design_pass'))
      : has('dfm_process_approval') ? (localText(language, 'ui.qualified'))
      : has('dfm_owner_process_acceptance') ? (localText(language, 'ui.owner_accepted_supplier_unverified'))
      : (localText(language, 'ui.unconfirmed'));
    const span = shortLayer(stack.start_layer) + '–' + shortLayer(stack.end_layer);
    const scope = req.find(r => r.field === 'dfm_process_scope')?.required_value;
    // Keep the expanded group stable across language changes.
    const state = spec?.planned && issue.severity === 'info' ? 'planned' : has('dfm_process_approval') ? 'approved'
      : has('dfm_owner_process_acceptance') ? 'owner' : 'unconfirmed';
    const key = JSON.stringify([state, drill, land, stack, spec?.side, scope, issue.severity]);
    const label = `${process} · ${span} · ${status}`;
    const hint = localText(language, 'ui.drill_0_mm_land_1_mm_expand', drill, land);
    return { key, label, hint, processGroup:true };
  } catch { return; }
}

export function groupDrcIssues(issues: DrcIssue[], language: Language = 'ja'): DrcIssueGroup[] {
  const byCode = new Map<string, DrcIssueGroup>();
  for (const issue of issues) {
    const review = viaReview(issue, language);
    const code = issue.code;
    const key = review ? code + '/' + review.key : code;
    let group = byCode.get(key);
    if (!group) {
      const meta = drcCodeMeta(code, language);
      group = { code, key, label: review?.label ?? meta.label, hint: review?.hint ?? meta.description,
        highestSeverity: issue.severity, issues: [], processGroup: review?.processGroup };
      byCode.set(key, group);
    }
    group.issues.push(issue);
    if (SEVERITY_RANK[issue.severity] < SEVERITY_RANK[group.highestSeverity]) group.highestSeverity = issue.severity;
  }
  const groups = Array.from(byCode.values());
  for (const group of groups) {
    group.issues.sort((a,b) => SEVERITY_RANK[a.severity] - SEVERITY_RANK[b.severity]);
    const example = group.issues.find(i => i.hint?.trim());
    if (example && !group.processGroup) group.hint = diagnosticHint(example, language, group.hint);
  }
  groups.sort((a, b) => {
    const sevDiff = SEVERITY_RANK[a.highestSeverity] - SEVERITY_RANK[b.highestSeverity];
    if (sevDiff !== 0) return sevDiff;
    if (b.issues.length !== a.issues.length) return b.issues.length - a.issues.length;
    return a.code.localeCompare(b.code);
  });
  return groups;
}

export function drcReviewCounts(groups: DrcIssueGroup[]) {
  const counts = { errors: 0, warnings: 0, info: 0 };
  for (const group of groups) {
    for (const issue of group.issues) {
      if (issue.severity === 'error') counts.errors++;
      else if (issue.severity === 'warning') counts.warnings++;
      else counts.info++;
      if (group.processGroup) break;
    }
  }
  return counts;
}
