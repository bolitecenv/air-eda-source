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

type LocalizedPcbaMeta = {
  label: string;
  category: string;
  description?: string;
  enLabel: string;
  enCategory: string;
  enDescription: string;
};

const PCBA_CODE_META: Record<string, LocalizedPcbaMeta> = {
  PCBA_SOURCING_MISSING: {
    label: '調達計画未保存',
    category: 'BOM',
    description: 'BOM / 調達計画が未保存のためフットプリント規約から推定チェックしています。正確な検証には部品表で LCSC 品番を保存してください。',
    enLabel: 'Sourcing plan not saved',
    enCategory: 'BOM',
    enDescription: 'Checking via footprint heuristics because BOM / sourcing is not saved. Save LCSC part numbers in the BOM for exact verification.',
  },
  PCBA_SOURCING_PENDING: {
    label: 'LCSC 品番未設定',
    category: 'BOM',
    description: '部品調達に LCSC 品番が未割り当ての実装対象部品があります。',
    enLabel: 'Missing LCSC part number',
    enCategory: 'BOM',
    enDescription: 'Some assembled parts do not have an LCSC part number assigned in sourcing.',
  },
  PCBA_UNPLACED_PART: {
    label: '未配置部品',
    category: 'BOM/CPL',
    description: '実装予定の部品が PCB 上に配置されていません。基板へ配置するか除外設定（hand / not_assembled）にしてください。',
    enLabel: 'Unplaced component',
    enCategory: 'BOM/CPL',
    enDescription: 'An assembled component is not placed on the PCB. Place it on the board or mark it as hand / not_assembled.',
  },
  PCBA_REFDES_COLLISION: {
    label: 'RefDes 重複',
    category: 'BOM/CPL',
    description: '階層展開後のリファレンス番号が重複しています。回路図側で一意な名前に変更してください。',
    enLabel: 'Duplicate RefDes',
    enCategory: 'BOM/CPL',
    enDescription: 'Reference designators collide after hierarchy expansion. Rename them uniquely in the schematic.',
  },
  PCBA_BOM_CPL_MISMATCH: {
    label: 'BOM/CPL 不整合',
    category: 'BOM/CPL',
    description: '出力 BOM と実装座標 (CPL) の対象部品数が一致していません。',
    enLabel: 'BOM/CPL mismatch',
    enCategory: 'BOM/CPL',
    enDescription: 'Assembled part counts differ between the exported BOM and pick-and-place CPL.',
  },
  PCBA_POLARIZED_ORIENTATION_UNVERIFIED: {
    label: '向き未確認',
    category: '向き・極性',
    description: '有極性・多ピン部品の JLCPCB 0° 回転補正が未検証です。「向き照合」を実行するか JLCPCB 3D プレビューで確認してください。',
    enLabel: 'Orientation unverified',
    enCategory: 'Orientation',
    enDescription: 'JLCPCB 0° rotation offset for a polarized or multi-pin part is unverified. Run Check orientation or verify in the JLCPCB 3D preview.',
  },
  PCBA_SMD_EDGE_CLEARANCE: {
    label: '基板端クリアランス',
    category: '外形',
    description: 'SMD パッドが基板外形（Vカット / ルーター端）に近すぎます。実装機クランプや基板分離時のクラック防止のため内側へ離してください。',
    enLabel: 'SMD pad edge clearance',
    enCategory: 'Outline',
    enDescription: 'An SMD pad is too close to the board edge (V-cut or routed edge). Move it inward to avoid fixture clamp collisions and depaneling stress.',
  },
  PCBA_SOLDER_MASK_BRIDGE: {
    label: 'マスクダム不足',
    category: 'レジスト',
    description: '異なるネットの隣接パッド間でソルダーマスクダム幅が不足し、はんだブリッジの恐れがあります。マスク拡張を抑えるか間隔を広げてください。',
    enLabel: 'Solder mask bridge too narrow',
    enCategory: 'Solder Mask',
    enDescription: 'Solder mask web between adjacent different-net pads is too narrow, risking solder bridges. Reduce mask expansion or increase pad spacing.',
  },
  PCBA_SCREW_HEAD_KEEPOUT: {
    label: 'ねじ頭干渉',
    category: '機構',
    description: '取付穴のねじ頭／ワッシャ想定範囲内に部品が近接しています。締結時の破損防止のため外側へ離してください。',
    enLabel: 'Screw head keepout',
    enCategory: 'Mechanical',
    enDescription: 'A component encroaches on the expected screw head or washer keepout around a mounting hole. Move it outward to prevent crushing.',
  },
  PCBA_TOMBSTONE_THERMAL_IMBALANCE: {
    label: '熱容量不均衡',
    category: 'リフロー',
    description: '2ピン SMD 部品の左右パッドで接続銅面積・配線幅が大きく異なり、リフロー時のトゥームストーン（部品立ち）リスクがあります。',
    enLabel: 'Thermal mass imbalance',
    enCategory: 'Reflow',
    enDescription: 'Connected copper area or trace width differs significantly across a 2-pin SMD part, increasing reflow tombstoning risk.',
  },
  PCBA_DOUBLE_SIDED_ASSEMBLY: {
    label: '両面実装',
    category: '区分',
    description: '表面・裏面の両方に SMD 部品が配置されているため、JLCPCB Economic ではなく Standard 実装が必要です。',
    enLabel: 'Double-sided assembly',
    enCategory: 'Service Tier',
    enDescription: 'SMD parts are placed on both sides of the board, requiring JLCPCB Standard assembly instead of Economic.',
  },
  PCBA_EXTENDED_PARTS_COUNT: {
    label: '拡張部品の種類数',
    category: '区分',
    description: 'JLCPCBの拡張部品の種類数が推奨上限を超えています。部品の共通化を検討してください。',
    enLabel: 'Extended part count',
    enCategory: 'Service Tier',
    enDescription: 'The number of unique Extended parts exceeds the advisory threshold. Consider consolidating parts.',
  },
  PCBA_ECONOMIC_EXTENDED_LIMIT: {
    label: '拡張部品上限',
    category: '区分',
    description: 'Economic PCBA の拡張部品（Extended）ユニーク種類上限を超過しています。',
    enLabel: 'Extended parts limit exceeded',
    enCategory: 'Service Tier',
    enDescription: 'Unique extended parts count exceeds the JLCPCB Economic PCBA limit.',
  },
  PCBA_TALL_PART_SHADOW: {
    label: '背高部品干渉',
    category: 'クリアランス',
    description: '背の高いコネクタやコンデンサに低背部品が近接し、実装ヘッド干渉やリフロー影になる恐れがあります。',
    enLabel: 'Tall component shadow',
    enCategory: 'Clearance',
    enDescription: 'A low-profile part is placed too close to a tall connector or capacitor, risking placement head collision or reflow shadowing.',
  },
  PCBA_FINE_PITCH_FIDUCIAL: {
    label: 'フィデューシャル不足',
    category: '光学基準',
    description: '0.55 mm 以下ファインピッチ部品がある実装面には、位置補正精度確保のため対角上に2個以上のフィデューシャル配置を推奨します。',
    enLabel: 'Insufficient fiducials',
    enCategory: 'Fiducials',
    enDescription: 'Faces with fine-pitch parts (<= 0.55 mm) should have at least 2 diagonal fiducial markers for optical alignment.',
  },
  PCBA_FIDUCIAL_SPAN: {
    label: 'フィデューシャル間隔',
    category: '光学基準',
    description: 'フィデューシャル同士の距離が基板対角線の 25% 未満です。なるべく離れた対角付近へ配置してください。',
    enLabel: 'Fiducial span too narrow',
    enCategory: 'Fiducials',
    enDescription: 'Distance between fiducials is less than 25% of the board diagonal. Place them near opposite corners.',
  },
  PCBA_FIDUCIAL_KEEPOUT: {
    label: 'フィデューシャル近接',
    category: '光学基準',
    description: '光学認識クリアランス範囲内に銅箔や部品が侵入しています。',
    enLabel: 'Fiducial keepout violation',
    enCategory: 'Fiducials',
    enDescription: 'Copper or components encroach on the fiducial optical clearance ring.',
  },
  PCBA_THERMAL_PAD_PASTE: {
    label: 'サーマルパッド分割',
    category: 'ペースト',
    description: '大面積サーマルパッドの過多はんだによる部品浮き・ボイド防止のため、ペースト Gerber をウィンドウペイン状に自動分割しました (IPC-7525)。',
    enLabel: 'Thermal pad paste segmentation',
    enCategory: 'Solder Paste',
    enDescription: 'Large thermal pad paste aperture was automatically split into IPC-7525 windowpanes to prevent solder floating and voiding.',
  },
  PCBA_STENCIL_AREA_RATIO: {
    label: 'ステンシル面積比',
    category: 'ペースト',
    description: 'IPC-7525 の推奨開口面積比を下回っており、はんだ抜け不良の恐れがあります。薄型ステンシルやパッド調整を検討してください。',
    enLabel: 'Stencil area ratio below target',
    enCategory: 'Solder Paste',
    enDescription: 'Aperture area ratio is below the IPC-7525 recommendation, risking poor paste release. Consider a thinner stencil or pad adjustment.',
  },
  PCBA_STENCIL_BRIDGE: {
    label: 'ステンシルウェブ幅',
    category: 'ペースト',
    description: 'ステンシル開口間の金属桟（ウェブ）幅が狭く、ペーストにじみやマスク破れの恐れがあります。',
    enLabel: 'Stencil web width too narrow',
    enCategory: 'Solder Paste',
    enDescription: 'Metal web between stencil apertures is too narrow, risking paste smearing or stencil tearing.',
  },
};

export function pcbaCodeMeta(
  code: string,
  language: Language = 'ja',
): { label: string; category: string; description?: string } {
  const key = code === 'PCBA_NO_SOURCING_PLAN' ? 'PCBA_SOURCING_MISSING'
    : code === 'PCBA_MOUNTING_HOLE_INTERFERENCE' ? 'PCBA_SCREW_HEAD_KEEPOUT'
    : code;
  const entry = PCBA_CODE_META[key];
  if (!entry) return { label: code.replace(/^PCBA_/, ''), category: 'PCBA' };
  return language === 'en'
    ? { label: entry.enLabel, category: entry.enCategory, description: entry.enDescription }
    : { label: entry.label, category: entry.category, description: entry.description };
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
  if (language === 'en') return isBack ? 'Bottom' : 'Top';
  return isBack ? '裏面' : '表面';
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
      const src =
        language === 'en'
          ? m[5] === 'package_heuristic' ? 'estimated' : m[5] === 'lcsc_override' ? 'rule' : 'unverified'
          : m[5] === 'package_heuristic' ? '推定' : m[5] === 'lcsc_override' ? '規則' : '未確認';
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
        sub: language === 'en' ? `min ${m[4]}` : `基準 ${m[4]}`,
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
        sub:
          language === 'en'
            ? hasPour ? 'one-sided pour' : 'asymmetric trace'
            : hasPour ? 'ベタ片側接続' : '配線幅非対称',
        metric: m[3].replace('/', ' / '),
      };
    }
  }

  if (issue.code === 'PCBA_FINE_PITCH_FIDUCIAL') {
    const m = msg.match(/^(\w+) face .*? with (\d+) fiducial/);
    if (m) {
      return {
        target: faceLabel(m[1], language),
        sub: language === 'en' ? 'min >= 2 (diagonal)' : '基準 >= 2個 (対角)',
        metric: language === 'en' ? `${m[2]}` : `${m[2]} 個`,
      };
    }
  }

  if (issue.code === 'PCBA_FIDUCIAL_SPAN') {
    const m = msg.match(/^(\w+) fiducials .*? ([0-9.]+ mm) \(< 25%/);
    if (m) {
      return {
        target: faceLabel(m[1], language),
        sub: language === 'en' ? 'narrow diagonal span' : '対角スパン不足',
        metric: m[2],
      };
    }
  }

  if (issue.code === 'PCBA_FIDUCIAL_KEEPOUT') {
    const m = msg.match(/^Pad (\S+) is ([0-9.]+ mm) from fiducial (\S+) .*? >= ([0-9.]+ mm)/);
    if (m) {
      return {
        target: `${m[3]} ↔ ${m[1]}`,
        sub: language === 'en' ? `min ${m[4]}` : `基準 ${m[4]}`,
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
          language === 'en'
            ? `${m[3]} panes · ${Math.round(parseFloat(m[4]))}%`
            : `${m[3]}分割 · ${Math.round(parseFloat(m[4]))}%`,
      };
    }
  }

  if (issue.code === 'PCBA_SMD_EDGE_CLEARANCE') {
    const m = msg.match(/^SMD pad (\S+) is ([0-9.]+ mm) from board edge .*? >= ([0-9.]+ mm)/);
    if (m) {
      return {
        target: m[1],
        sub: language === 'en' ? `min ${m[3]}` : `基準 ${m[3]}`,
        metric: m[2],
      };
    }
  }

  if (issue.code === 'PCBA_SCREW_HEAD_KEEPOUT' || issue.code === 'PCBA_MOUNTING_HOLE_INTERFERENCE') {
    const m = msg.match(/^Part (\S+) is ([0-9.]+ mm) from mounting hole (\S+)/);
    if (m) {
      return {
        target: `${shortRefdes(m[1])} ↔ ${m[3]}`,
        sub: language === 'en' ? 'screw head clearance' : 'ねじ頭干渉',
        metric: m[2],
      };
    }
  }

  if (issue.code === 'PCBA_TALL_PART_SHADOW') {
    const m = msg.match(/part (\S+) \(h=([^)]+)\) is ([0-9.]+ mm) from tall part (\S+)/);
    if (m) {
      return {
        target: `${shortRefdes(m[1])} ↔ ${shortRefdes(m[4])}`,
        sub: language === 'en' ? `height ${m[2]}` : `高さ ${m[2]}`,
        metric: m[3],
      };
    }
  }

  if (issue.code === 'PCBA_STENCIL_AREA_RATIO') {
    const m = msg.match(/for (\S+) has IPC-7525 area ratio ([0-9.]+) \(< ([0-9.]+)/);
    if (m) {
      return {
        target: m[1],
        sub: language === 'en' ? `min >= ${m[3]}` : `基準 >= ${m[3]}`,
        metric: language === 'en' ? `ratio ${m[2]}` : `面積比 ${m[2]}`,
      };
    }
  }

  if (issue.code === 'PCBA_STENCIL_BRIDGE') {
    const m = msg.match(/between (\S+) and (\S+) is ([0-9.]+ mm) \(< ([0-9.]+ mm)/);
    if (m) {
      return {
        target: `${m[1]}–${m[2]}`,
        sub: language === 'en' ? `min ${m[4]}` : `基準 ${m[4]}`,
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
        metric: language === 'en' ? 'unplaced' : '未配置',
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
