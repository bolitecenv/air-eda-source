import type { DrcIssue } from './types';

export type CompactDrcRow = {
  target: string;
  sub?: string;
  metric: string;
};

export type DrcIssueGroup = {
  code: string;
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

const DRC_CODE_META: Record<string, { label: string; description?: string }> = {
  DFM_NON_45_SEGMENT: {
    label: '45°以外の配線',
    description: '水平・垂直・45°以外の角度を含む配線です。自動配線やステッチの斜め区間で参考通知されます。',
  },
  DFM_SHORT_SEGMENT: {
    label: '短い配線セグメント',
    description: '0.3 mm 未満の極短配線セグメントです。製造は可能ですが、隣接セグメントへの統合や整理を推奨します。',
  },
  DFM_OVERLAPPING_TRACE: {
    label: '重複配線セグメント',
    description: '同一ネットの配線が同軸上で重なっています。余分な重複をマージ・削除するとデータが整理されます。',
  },
  DFM_VIA_IN_PAD_PROCESS: {
    label: 'パッド内ビア工程未確認',
    description: 'SMDパッド上のビアに対する樹脂充填・銅キャップ（POFV）工程の確認が必要です。',
  },
  DFM_VIA_TO_PAD: {
    label: 'ビア〜パッド間隔',
    description: 'ビア穴端と隣接 SMD パッド間の余裕が製造・実装推奨値より狭くなっています。',
  },
  DFM_THT_TO_SMD: {
    label: 'THT〜SMD パッド間隔',
    description: 'スルーホールと SMD パッド間の距離です。手はんだ／リフロー混在時の参考距離として通知されます。',
  },
  DFM_SILK_WIDTH: {
    label: 'シルク線幅不足',
    description: 'シルク印刷の最小線幅を下回っています。かすれ防止のため太くすることを推奨します。',
  },
  DFM_SILK_PAD: {
    label: 'シルク〜パッド干渉',
    description: 'シルク文字や枠線が銅箔パッドに近接・重複しています。印刷欠けや実装性低下の恐れがあります。',
  },
  DFM_SILK_HOLE: {
    label: 'シルク〜穴干渉',
    description: 'シルク印刷がドリル穴またはパッド穴に近接・重なっています。穴縁で文字が切れる恐れがあります。',
  },
  DFM_CHECKS_DISABLED: {
    label: '製造チェック無効',
    description: '設計ルールの製造チェックが無効化されています。',
  },
  BOARD_COPPER_SHORT: {
    label: '銅箔ショート',
    description: '異なるネットの銅箔同士が最小間隔を下回っているか短絡しています。配線修正が必要です。',
  },
  BOARD_COPPER_CLEARANCE: {
    label: '銅箔クリアランス不足',
    description: '異なるネットの配線・銅箔間のクリアランスが設計ルール未満です。',
  },
  BOARD_TRACE_PAD_CLEARANCE: {
    label: '配線〜パッド間隔不足',
    description: '異なるネットの配線とパッドのクリアランスが設計ルール未満です。',
  },
  BOARD_VIA_SHORT: {
    label: 'ビアショート',
    description: '異なるネットのビアと配線・銅箔が短絡しています。',
  },
  BOARD_VIA_TRACK_CLEARANCE: {
    label: 'ビア〜配線間隔不足',
    description: 'ビアと別ネット配線の間隔が設計ルール未満です。',
  },
  BOARD_VIA_PAD_SHORT: {
    label: 'ビア〜パッドショート',
    description: 'ビアと別ネットパッドが短絡しています。',
  },
  BOARD_VIA_PAD_CLEARANCE: {
    label: 'ビア〜パッド間隔不足',
    description: 'ビアと別ネットパッド間の間隔が設計ルールまたは実装推奨値未満です。',
  },
  BOARD_VIA_VIA_OVERLAP: {
    label: 'ビア重複',
    description: '同一座標または極近接位置にビアが重複しています。',
  },
  BOARD_NET_UNROUTED: {
    label: '未配線ネット',
    description: 'ラッツネストが残っている未接続パッドが存在します。',
  },
  BOARD_PART_OVERLAP: {
    label: '部品コートヤード重なり',
    description: '部品同士の配置領域（コートヤード）が重なっており、実装時に干渉する恐れがあります。',
  },
  BOARD_ZONE_CLEARANCE: {
    label: 'ベタ〜クリアランス不足',
    description: '銅ベタ（ゾーン）と他オブジェクトの間隔が設定ルール未満です。',
  },
  BOARD_DIFF_PAIR_SPACING: {
    label: '差動ペア間隔異常',
    description: '差動ペアの線間ギャップが制約ルールから外れています。',
  },
  BOARD_KEEPOUT_VIOLATION: {
    label: 'キープアウト侵害',
    description: '禁止領域（キープアウト）内に配線や部品が入っています。',
  },
  BOARD_HOLE_CLEARANCE: {
    label: '穴〜銅箔クリアランス不足',
    description: 'ドリル穴と周囲銅箔のクリアランスが不足しています。',
  },
  BOARD_VIA_SIZE_RULE: {
    label: 'ビア径・穴径ルール外',
    description: 'ビアの外径・穴径が設計ルールの最小値を下回っています。',
  },
  BOARD_PTH_ANNULAR_WIDTH: {
    label: 'PTH ランド環状幅不足',
    description: 'スルーホールパッドの環状幅（アニュラリング）がルール未満です。',
  },
  PTH_ANNULAR_RING: {
    label: 'PTH ランド環状幅',
    description: 'スルーホールパッドの銅箔リング幅が製造推奨基準より狭くなっています。',
  },
  DFM_PTH_ANNULAR_RING: {
    label: 'PTH ランド環状幅',
    description: 'スルーホールパッドの銅箔リング幅が製造推奨基準より狭くなっています。',
  },
  BOARD_SILK_EDGE: {
    label: 'シルク〜基板端干渉',
    description: 'シルクが基板外形線に近接・はみ出しています。',
  },
  BOARD_SILK_MASK_CLEARANCE: {
    label: 'シルク〜レジスト開口干渉',
    description: 'シルクがソルダーマスク開口部に重なっています。',
  },
  BOARD_SILK_HOLE_CLEARANCE: {
    label: 'シルク〜穴クリアランス不足',
    description: 'シルクと穴の間隔が不足しています。',
  },
  BOARD_COMPONENT_HEIGHT: {
    label: '部品高さ超過',
    description: '機械的高さ制限エリアの上限を超えている部品があります。',
  },
  BOARD_COMPONENT_HEIGHT_UNVERIFIED: {
    label: '部品高さ未検証',
    description: '3D モデルまたは部品高さ情報が未確認のため高さチェックを行えません。',
  },
  BOARD_PLACEMENT_GROUP_SPREAD: {
    label: '配置グループ分散超過',
    description: '同一配置グループ内の部品が指定範囲以上に離れています。',
  },
  MFG_PTH_DRILL_UNSUPPORTED: {
    label: '非対応ドリル形状',
    description: '出力できない長穴・特殊穴定義が含まれています。',
  },
  MFG_IMPORT_INCOMPLETE: {
    label: 'インポート未復元要素',
    description: 'インポート時に完全再現できなかった要素があります。',
  },
  MFG_IMPORTED_ZONE_FILL_STALE: {
    label: 'ベタ塗り未更新',
    description: '配線や部品変更後に銅ベタが再充填されていません。',
  },
  MFG_IMPORTED_ZONE_FILL_INVALID: {
    label: 'ベタ塗り破損',
    description: 'インポートされたベタ塗り形状が無効です。再充填してください。',
  },
  MFG_IMPORTED_ZONE_UNFILLED: {
    label: 'ベタ塗り未実行',
    description: '枠線のみの未充填ゾーンが存在します。',
  },
};

export function drcCodeMeta(code: string): { label: string; description?: string } {
  return DRC_CODE_META[code] ?? { label: code.replace(/^(DRC_|BOARD_|DFM_|MFG_)/, '') };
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

export function formatDrcIssueRow(issue: DrcIssue): CompactDrcRow {
  const msg = issue.message;
  const loc = issue.location;

  if (issue.code === 'DFM_NON_45_SEGMENT') {
    const m = msg.match(/^Trace (\S+) on (\S+) is ([0-9.]+) degrees off/);
    if (m) {
      return {
        target: readableTraceTarget(m[1], loc?.net_name),
        sub: shortLayer(m[2]),
        metric: `${Number(m[3]).toFixed(1)}° ずれ`,
      };
    }
  }

  if (issue.code === 'DFM_SHORT_SEGMENT') {
    const m = msg.match(/^Trace (\S+) on (\S+) is ([0-9.]+) mm long; house rule requires >= ([0-9.]+) mm/);
    if (m) {
      return {
        target: readableTraceTarget(m[1], loc?.net_name),
        sub: `${shortLayer(m[2])} · 基準 ${m[4]} mm`,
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
        metric: `${Number(m[3]).toFixed(2)} mm 重複`,
      };
    }
  }

  if (issue.code === 'BOARD_PART_OVERLAP') {
    const m = msg.match(/^Footprints (\S+) and (\S+) overlap$/);
    if (m) {
      return { target: `${m[1]} ↔ ${m[2]}`, metric: '重なり' };
    }
  }

  if (issue.code === 'BOARD_NET_UNROUTED') {
    return {
      target: loc?.net_name?.trim() || msg.replace(/^Net\s+/i, ''),
      metric: '未配線',
    };
  }

  const mmMatch = msg.match(/([0-9.]+)\s*mm\b/);
  const layerMatch = msg.match(/\b(front_copper|back_copper|in\d+_copper|front_silkscreen|back_silkscreen)\b/);
  const target =
    loc?.net_name?.trim()
    || loc?.part_id?.trim()
    || (loc?.trace_id ? readableTraceTarget(loc.trace_id) : undefined)
    || loc?.via_id?.trim()
    || drcCodeMeta(issue.code).label;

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
    metric: msg,
  };
}

export function groupDrcIssues(issues: DrcIssue[]): DrcIssueGroup[] {
  const byCode = new Map<string, DrcIssue[]>();
  for (const issue of issues) {
    const bucket = byCode.get(issue.code);
    if (bucket) {
      bucket.push(issue);
    } else {
      byCode.set(issue.code, [issue]);
    }
  }
  const groups: DrcIssueGroup[] = [];
  for (const [code, list] of byCode) {
    let highest: 'error' | 'warning' | 'info' = 'info';
    for (const item of list) {
      if (SEVERITY_RANK[item.severity] < SEVERITY_RANK[highest]) {
        highest = item.severity;
      }
    }
    const sorted = [...list].sort((a, b) => SEVERITY_RANK[a.severity] - SEVERITY_RANK[b.severity]);
    const meta = drcCodeMeta(code);
    const backendHint = sorted.find((i) => i.hint?.trim())?.hint?.trim();
    groups.push({
      code,
      label: meta.label,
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
