import { hasText, localText } from '../common/catalog';
import { diagnosticMessage } from '../common/diagnostics';
import type { Language } from '../common/language';
import type { DrcIssue } from './types';

export type PcbaProfile = 'jlcpcb_economic' | 'jlcpcb_standard' | 'general_smt';

export type PcbaSummary = {
  errors: number;
  warnings: number;
  info: number;
  assembled_count: number;
  front_smt: number;
  back_smt: number;
  unplaced_count: number;
  verified_orientation_count: number;
  unverified_orientation_count: number;
  polarized_unverified_count: number;
  non_polarized_unverified_count: number;
  extended_unique_parts: number;
  recommended_service: 'economic' | 'standard' | string;
};

export type PcbaCheckReport = {
  project_id: string;
  profile: PcbaProfile;
  applicable: boolean;
  summary: PcbaSummary;
  issues: DrcIssue[];
};

export type ResolveOrientationsResponse = {
  project_id: string;
  revision: string;
  applied_to_reviews: boolean;
  matched_count: number;
  results: Array<{
    candidate_id: string;
    footprint_ref: string;
    status: string;
    offset_deg?: number;
    fallback_offset_deg?: number;
    source?: string;
    fallback_source?: string;
    error?: string;
  }>;
};

export type BoardIssueMarker = {
  id: string;
  x: number;
  y: number;
  severity: 'error' | 'warning' | 'info';
  count: number;
  primaryIssue: DrcIssue;
  issues: DrcIssue[];
};

export type PcbaIssueGroup = {
  code: string;
  label: string;
  category: string;
  hint?: string;
  highestSeverity: 'error' | 'warning' | 'info';
  issues: DrcIssue[];
};

export type CompactPcbaRow = {
  target: string;
  metric: string;
  sub?: string;
};

export const PCBA_PROFILES: Array<{ id: PcbaProfile; label: string }> = [
  { id: 'jlcpcb_economic', label: 'JLCPCB Economic' },
  { id: 'jlcpcb_standard', label: 'JLCPCB Standard' },
  { id: 'general_smt', label: 'General SMT' },
];

const SEVERITY_RANK: Record<'error' | 'warning' | 'info', number> = {
  error: 0,
  warning: 1,
  info: 2,
};

export function pcbaCodeMeta(
  code: string,
  language: Language = 'ja',
): { label: string; category: string; description?: string } {
  const key = code === 'PCBA_NO_SOURCING_PLAN' ? 'PCBA_SOURCING_MISSING'
    : code === 'PCBA_MOUNTING_HOLE_INTERFERENCE' ? 'PCBA_SCREW_HEAD_KEEPOUT'
    : code;
  if (!hasText('label.' + key)) return { label: code.replace(/^PCBA_/, ''), category: 'PCBA' };
  return {
    label: localText(language, 'label.' + key),
    category: localText(language, 'category.' + key),
    description: localText(language, 'description.' + key),
  };
}

function shortRefdes(raw: string): string {
  const parts = raw.trim().split('/');
  return parts[parts.length - 1] || raw.trim();
}

function shortFootprint(raw: string): string {
  const local = (raw.split(':').pop() ?? raw).trim();
  if (/USB_C/i.test(local)) return 'USB-C';
  if (/B3U-3000P/i.test(local)) return 'B3U-3000P';
  if (/Crystal_SMD_([^_]+)/i.test(local)) {
    return local.match(/Crystal_SMD_([^_]+)/i)?.[1] ?? local;
  }
  if (/^(QFN-[^_-]+|VSSOP-\d+|SOIC-\d+|SOT-\d+-\d+|LED_\d+)/i.test(local)) {
    return local.match(/^(QFN-\d+(?:-1EP)?|VSSOP-\d+|SOIC-\d+|SOT-\d+-\d+|LED_\d+)/i)?.[1] ?? local;
  }
  return local.replace(/_1608Metric$/i, '').replace(/_\d+(\.\d+)?x\d+(\.\d+)?mm.*$/i, '');
}

function faceLabel(raw: string, language: Language): string {
  const isBack = raw.toLowerCase() === 'back';
  return localText(language, isBack ? 'ui.bottomSide' : 'ui.topSide');
}

export function formatPcbaIssueRow(issue: DrcIssue, language: Language = 'ja'): CompactPcbaRow {
  const msg = issue.message;

  if (issue.code === 'PCBA_POLARIZED_ORIENTATION_UNVERIFIED') {
    const m = msg.match(
      /^Polarized part (\S+) \(([^,]+),\s*([^)]+)\) rotation offset \(([^)]+)\) is (\S+)/,
    );
    if (m) {
      const ref = shortRefdes(m[1]);
      const fp = shortFootprint(m[2]);
      const lcsc = m[3] === 'no LCSC ID' ? undefined : m[3];
      const deg = m[4];
      const src = localText(language, m[5] === 'package_heuristic' ? 'ui.estimated' : m[5] === 'lcsc_override' ? 'ui.rule' : 'ui.unverified');
      return {
        target: ref,
        sub: lcsc ? `${fp} · ${lcsc}` : fp,
        metric: `${deg} (${src})`,
      };
    }
  }

  if (issue.code === 'PCBA_SOLDER_MASK_BRIDGE') {
    const m = msg.match(
      /^Solder mask web between (\S+) and (\S+) is ([0-9.]+ mm) \(< ([0-9.]+ mm)/,
    );
    if (m) {
      return {
        target: `${m[1]}–${m[2]}`,
        sub: localText(language, 'ui.min_0', m[4]),
        metric: m[3],
      };
    }
  }

  if (issue.code === 'PCBA_TOMBSTONE_THERMAL_IMBALANCE') {
    const m = msg.match(
      /^2-pin SMD part (\S+) .*?solid pour: ([^,]+), max trace: ([0-9.]+\/[0-9.]+ mm)/,
    );
    if (m) {
      const hasPour = m[2].includes('true');
      return {
        target: shortRefdes(m[1]),
        sub: localText(language, hasPour ? 'ui.pourSide' : 'ui.asymTrace'),
        metric: m[3].replace('/', ' / '),
      };
    }
  }

  if (issue.code === 'PCBA_FINE_PITCH_FIDUCIAL') {
    const m = msg.match(/^(\w+) face .*? with (\d+) fiducial/);
    if (m) {
      return {
        target: faceLabel(m[1], language),
        sub: localText(language, 'ui.min_2_diagonal'),
        metric: localText(language, 'ui.0_4', m[2]),
      };
    }
  }

  if (issue.code === 'PCBA_FIDUCIAL_SPAN') {
    const m = msg.match(/^(\w+) fiducials .*? ([0-9.]+ mm) \(< 25%/);
    if (m) {
      return {
        target: faceLabel(m[1], language),
        sub: localText(language, 'ui.narrow_diagonal_span'),
        metric: m[2],
      };
    }
  }

  if (issue.code === 'PCBA_FIDUCIAL_KEEPOUT') {
    const m = msg.match(/^Pad (\S+) is ([0-9.]+ mm) from fiducial (\S+) .*? >= ([0-9.]+ mm)/);
    if (m) {
      return {
        target: `${m[3]} ↔ ${m[1]}`,
        sub: localText(language, 'ui.min_0', m[4]),
        metric: m[2],
      };
    }
  }

  if (issue.code === 'PCBA_THERMAL_PAD_PASTE') {
    const m = msg.match(
      /^Large exposed pad (\S+) \(([^)]+)\) segmented into (\d+) stencil windowpanes \(([0-9.]+%)/,
    );
    if (m) {
      return {
        target: m[1],
        sub: m[2],
        metric:
          localText(language, 'ui.0_panes_1', m[3], Math.round(parseFloat(m[4]))),
      };
    }
  }

  if (issue.code === 'PCBA_SMD_EDGE_CLEARANCE') {
    const m = msg.match(/^SMD pad (\S+) is ([0-9.]+ mm) from board edge .*? >= ([0-9.]+ mm)/);
    if (m) {
      return {
        target: m[1],
        sub: localText(language, 'ui.min_0', m[3]),
        metric: m[2],
      };
    }
  }

  if (issue.code === 'PCBA_SCREW_HEAD_KEEPOUT' || issue.code === 'PCBA_MOUNTING_HOLE_INTERFERENCE') {
    const m = msg.match(/^Part (\S+) is ([0-9.]+ mm) from mounting hole (\S+)/);
    if (m) {
      return {
        target: `${shortRefdes(m[1])} ↔ ${m[3]}`,
        sub: localText(language, 'ui.screw_head_clearance'),
        metric: m[2],
      };
    }
  }

  if (issue.code === 'PCBA_TALL_PART_SHADOW') {
    const m = msg.match(/part (\S+) \(h=([^)]+)\) is ([0-9.]+ mm) from tall part (\S+)/);
    if (m) {
      return {
        target: `${shortRefdes(m[1])} ↔ ${shortRefdes(m[4])}`,
        sub: localText(language, 'ui.height_0', m[2]),
        metric: m[3],
      };
    }
  }

  if (issue.code === 'PCBA_STENCIL_AREA_RATIO') {
    const m = msg.match(/for (\S+) has IPC-7525 area ratio ([0-9.]+) \(< ([0-9.]+)/);
    if (m) {
      return {
        target: m[1],
        sub: localText(language, 'ui.min_0_2', m[3]),
        metric: localText(language, 'ui.ratio_0', m[2]),
      };
    }
  }

  if (issue.code === 'PCBA_STENCIL_BRIDGE') {
    const m = msg.match(/between (\S+) and (\S+) is ([0-9.]+ mm) \(< ([0-9.]+ mm)/);
    if (m) {
      return {
        target: `${m[1]}–${m[2]}`,
        sub: localText(language, 'ui.min_0', m[4]),
        metric: m[3],
      };
    }
  }

  if (issue.code === 'PCBA_UNPLACED_PART') {
    const m = msg.match(/^Assembled part (\S+) \(([^)]+)\)/);
    if (m) {
      return {
        target: shortRefdes(m[1]),
        sub: shortFootprint(m[2]),
        metric: localText(language, 'ui.unplaced'),
      };
    }
  }

  return {
    target: pcbaCodeMeta(issue.code, language).label,
    metric: diagnosticMessage(issue,language),
  };
}

export function filterPcbaIssues(
  issues: DrcIssue[],
  filter: 'all' | 'issues' | 'error' | 'warning' | 'info',
): DrcIssue[] {
  if (filter === 'all') return issues;
  if (filter === 'issues') {
    return issues.filter((issue) => issue.severity === 'error' || issue.severity === 'warning');
  }
  return issues.filter((issue) => issue.severity === filter);
}

export function groupPcbaIssues(issues: DrcIssue[], language: Language = 'ja'): PcbaIssueGroup[] {
  const byCode = new Map<string, DrcIssue[]>();
  for (const issue of issues) {
    const bucket = byCode.get(issue.code);
    if (bucket) {
      bucket.push(issue);
    } else {
      byCode.set(issue.code, [issue]);
    }
  }
  const groups: PcbaIssueGroup[] = [];
  for (const [code, list] of byCode) {
    const meta = pcbaCodeMeta(code, language);
    let highest: 'error' | 'warning' | 'info' = 'info';
    for (const item of list) {
      if (SEVERITY_RANK[item.severity] < SEVERITY_RANK[highest]) {
        highest = item.severity;
      }
    }
    const sorted = [...list].sort((a, b) => SEVERITY_RANK[a.severity] - SEVERITY_RANK[b.severity]);
    const backendHint = sorted.find((i) => i.hint?.trim())?.hint?.trim();
    groups.push({
      code,
      label: meta.label,
      category: meta.category,
      hint: meta.description ?? backendHint,
      highestSeverity: highest,
      issues: sorted,
    });
  }
  groups.sort((a, b) => {
    const sevDiff = SEVERITY_RANK[a.highestSeverity] - SEVERITY_RANK[b.highestSeverity];
    if (sevDiff !== 0) return sevDiff;
    if (b.issues.length !== a.issues.length) return b.issues.length - a.issues.length;
    return a.code.localeCompare(b.code);
  });
  return groups;
}

export function extractSpatialIssueMarkers(
  issues: DrcIssue[],
  snapTolerance = 0.5,
): BoardIssueMarker[] {
  const markers: BoardIssueMarker[] = [];
  for (const issue of issues) {
    const x = issue.location?.x;
    const y = issue.location?.y;
    if (typeof x !== 'number' || typeof y !== 'number' || !Number.isFinite(x) || !Number.isFinite(y)) {
      continue;
    }
    const existing = markers.find(
      (marker) => Math.hypot(marker.x - x, marker.y - y) <= snapTolerance,
    );
    if (existing) {
      existing.issues.push(issue);
      existing.count = existing.issues.length;
      if (SEVERITY_RANK[issue.severity] < SEVERITY_RANK[existing.severity]) {
        existing.severity = issue.severity;
        existing.primaryIssue = issue;
      }
    } else {
      markers.push({
        id: `${markers.length}-${issue.code}-${x.toFixed(1)}-${y.toFixed(1)}`,
        x,
        y,
        severity: issue.severity,
        count: 1,
        primaryIssue: issue,
        issues: [issue],
      });
    }
  }
  // Draw info/warning pins underneath error pins so errors remain on top cleanly.
  return markers.sort((a, b) => SEVERITY_RANK[b.severity] - SEVERITY_RANK[a.severity]);
}
