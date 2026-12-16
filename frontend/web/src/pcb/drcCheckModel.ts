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

type LocalizedDrcMeta = {
  label: string;
  description?: string;
  enLabel: string;
  enDescription?: string;
};

export const DRC_CODE_META: Record<string, LocalizedDrcMeta> = {
  BOARD_COMPONENT_NOT_PLACED: { label: '未配置部品', enLabel: 'Component not placed', description: '部品のフットプリントを基板に配置してください。' },
  BOARD_CONNECTIVITY_REGRESSION: { label: '接続の欠落', enLabel: 'Connectivity regression', description: '変更前後の接続先を比較してください。' },
  BOARD_COPPER_OUTSIDE_OUTLINE: { label: '外形を超える銅箔', enLabel: 'Copper outside outline', description: '配線と銅箔を基板内に収めてください。' },
  BOARD_DESIGN_RULES_LAYER_MISMATCH: { label: '層数と設計ルールの不一致', enLabel: 'Design rules layer mismatch', description: '積層に合った設計ルールを選択してください。' },
  BOARD_DIFF_PAIR_NET_MISSING: { label: '差動ペアのネット不足', enLabel: 'Diff pair net missing', description: '正負のネット名と割り当てを確認してください。' },
  BOARD_DIFF_PAIR_SKEW: { label: '差動ペアの長さ差', enLabel: 'Diff pair skew', description: 'ペアの長さ差を許容範囲に収めてください。' },
  BOARD_DUPLICATE_COMPONENT_REALIZATION: { label: '同じ部品の重複配置', enLabel: 'Duplicate component realization', description: '部品とフットプリントの対応を確認してください。' },
  BOARD_DUPLICATE_PART_ID: { label: '基板部品IDの重複', enLabel: 'Duplicate part id', description: '各フットプリントに固有のIDを割り当ててください。' },
  BOARD_EDGE_CLEARANCE: { label: '銅箔と基板端の間隔', enLabel: 'Edge clearance', description: '配線を基板端から離してください。' },
  BOARD_FABRICATION_PROFILE_INVALID: { label: '製造条件の不整合', enLabel: 'Fabrication profile invalid', description: '設計ルールの製造プロファイルを確認してください。' },
  BOARD_OUTLINE_INVALID: { label: '基板外形が無効', enLabel: 'Outline invalid', description: '外形の閉じ方や交差を確認してください。' },
  BOARD_PAD_EDGE_CLEARANCE: { label: 'パッドと基板端の間隔', enLabel: 'Pad edge clearance', description: 'パッドと基板端の間隔を広げてください。' },
  BOARD_PAD_OUTSIDE_OUTLINE: { label: '基板外のパッド', enLabel: 'Pad outside outline', description: 'パッドと基板外形の位置を確認してください。' },
  BOARD_PART_FOOTPRINT_MISSING: { label: 'フットプリント未割り当て', enLabel: 'Part footprint missing', description: '配線前にフットプリントを割り当ててください。' },
  BOARD_PART_INVALID_LAYER: { label: '実装面が無効', enLabel: 'Part invalid layer', description: '表面か裏面を選択してください。' },
  BOARD_PART_UNKNOWN_COMPONENT: { label: '基板部品の参照先不明', enLabel: 'Part unknown component', description: '回路図の部品と基板上の配置を照合してください。' },
  BOARD_PLACEMENT_PAD_CLEARANCE: { label: '配置によるパッド間隔不足', enLabel: 'Placement pad clearance', description: '部品間の距離を広げてください。' },
  BOARD_REDUNDANT_BRANCH: { label: '余分な分岐', enLabel: 'Redundant branch', description: '接続を維持できるか確認してから分岐を整理してください。' },
  BOARD_SHORT: { label: '短絡', enLabel: 'Short', description: '異なるネットの接触を解消してください。' },
  BOARD_SILK_ARTWORK: { label: 'シルク図形', enLabel: 'Silk artwork', description: 'シルクの形状と印刷条件を確認してください。' },
  BOARD_SILK_INVALID: { label: 'シルク形状が無効', enLabel: 'Silk invalid', description: '閉じた輪郭や線幅を確認してください。' },
  BOARD_SILK_POLICY_INVALID: { label: 'シルクの製造条件が無効', enLabel: 'Silk policy invalid', description: '印刷に必要な最小幅と間隔を確認してください。' },
  BOARD_SOLDERMASK_EXPANSION_INVALID: { label: 'レジスト開口の拡張量が無効', enLabel: 'Soldermask expansion invalid', description: 'ソルダーマスクの拡張量を確認してください。' },
  BOARD_TRACE_NONPOSITIVE_WIDTH: { label: '配線幅が無効', enLabel: 'Trace nonpositive width', description: '配線幅を正の値に設定してください。' },
  BOARD_TRACK_TOO_THIN: { label: '最小配線幅の不足', enLabel: 'Track too thin', description: '製造ルールの下限以上に配線幅を広げてください。' },
  BOARD_VIA_DRILL_TOO_LARGE: { label: 'ビア穴径が過大', enLabel: 'Via drill too large', description: '穴径をランド径より小さくしてください。' },
  BOARD_VIA_EDGE_CLEARANCE: { label: 'ビアと基板端の間隔', enLabel: 'Via edge clearance', description: 'ビアを基板端から離してください。' },
  BOARD_VIA_OUTSIDE_OUTLINE: { label: '基板外のビア', enLabel: 'Via outside outline', description: 'ビアの位置と基板外形を確認してください。' },
  BOARD_VIA_VIA_CLEARANCE: { label: 'ビア間隔不足', enLabel: 'Via via clearance', description: 'ビアのランド間隔を広げてください。' },
  BOARD_VIA_VIA_SHORT: { label: 'ビア同士の短絡', enLabel: 'Via via short', description: '異なるネットのビアの接触を解消してください。' },
  DFM_ACUTE_CORNER: { label: '銅箔の鋭角', enLabel: 'Acute corner', description: '接合部を確認し、鋭角が残らないようにしてください。' },
  DFM_MASK_POUR_CLEARANCE: { label: 'マスク開口とベタの間隔', enLabel: 'Mask pour clearance', description: '開口からの銅箔露出を確認してください。' },
  DFM_ORPHAN_COPPER: { label: '孤立銅箔', enLabel: 'Orphan copper', description: '同一ネットのパッドへの接続を確認してください。' },
  DFM_PAD_SPACING: { label: 'パッド間隔不足', enLabel: 'Pad spacing', description: 'パッドと周囲の銅箔の間隔を確保してください。' },
  DFM_POUR_NECK_UNCHECKED: { label: '銅箔のくびれ未検査', enLabel: 'Pour neck unchecked', description: 'ベタの状態を確認して再検査してください。' },
  DFM_TRACE_PAD_SPACING: { label: '配線とパッドの間隔不足', enLabel: 'Trace pad spacing', description: '保存された製造条件の最小間隔を確保してください。' },
  DFM_TRACE_SPACING: { label: '配線間隔不足', enLabel: 'Trace spacing', description: '保存された製造条件の最小間隔を確保してください。' },
  DFM_VIA_ANNULAR_RING: { label: 'ビアの環状幅不足', enLabel: 'Via annular ring', description: '穴径とランド径を見直してください。' },
  MFG_ARTWORK_INVALID: { label: '製造用図形が無効', enLabel: 'Artwork invalid', description: '製造出力する図形を確認してください。' },
  MFG_CAM_INCOMPLETE: { label: '製造データの不足', enLabel: 'CAM incomplete', description: '製造ファイル一式が揃っているか確認してください。' },
  MFG_COPPER_GRAPHIC_INVALID: { label: '銅箔図形が無効', enLabel: 'Copper graphic invalid', description: '銅箔の形状と所属ネットを確認してください。' },
  MFG_COPPER_GRAPHIC_UNREVIEWED: { label: '銅箔図形の未確認', enLabel: 'Copper graphic unreviewed', description: '銅箔の接続先を確認してください。' },
  MFG_CRITICAL_PART_EVIDENCE_UNSTRUCTURED: { label: '重要部品の確認資料が未整理', enLabel: 'Critical part evidence unstructured', description: 'ピン表とパッケージ図、推奨ランドの出典を記録してください。' },
  MFG_CRITICAL_PART_UNVERIFIED: { label: '重要部品が未確認', enLabel: 'Critical part unverified', description: '部品の一次資料と設計を照合してください。' },
  MFG_GERBER_OUTLINE_SELF_CHECK: { label: 'ガーバー外形の検証', enLabel: 'Gerber outline self check', description: '基板外形と出力結果の一致を確認してください。' },
  MFG_STACKUP_INVALID: { label: '積層構成が無効', enLabel: 'Stackup invalid', description: '基板の層数と厚みを照合してください。' },
  MFG_VIA_HOLE_CLEARANCE: { label: 'ビア穴の間隔不足', enLabel: 'Via hole clearance', description: 'ドリル穴の端同士の間隔を広げてください。' },
  MFG_VIA_SPAN_INVALID: { label: 'ビアの層範囲が無効', enLabel: 'Via span invalid', description: 'ビアの開始層と終了層を確認してください。' },
  DFM_NON_45_SEGMENT: {
    label: '45°以外の配線',
    description: '水平・垂直・45°以外の角度を含む配線です。自動配線やステッチの斜め区間で参考通知されます。',
    enLabel: 'Non-45° trace angle',
    enDescription: 'Trace segment at an angle other than 0°, 45°, or 90°. Reported for reference on diagonal autorouter or stitch segments.',
  },
  DFM_SHORT_SEGMENT: {
    label: '短い配線セグメント',
    description: '0.3 mm 未満の極短配線セグメントです。製造は可能ですが、隣接セグメントへの統合や整理を推奨します。',
    enLabel: 'Short trace segment',
    enDescription: 'Very short trace segment under 0.3 mm. Manufacturable, but merging with adjacent segments is recommended.',
  },
  DFM_OVERLAPPING_TRACE: {
    label: '重複配線セグメント',
    description: '同一ネットの配線が同軸上で重なっています。余分な重複をマージ・削除するとデータが整理されます。',
    enLabel: 'Overlapping trace segment',
    enDescription: 'Same-net traces overlap collinearly. Merging or removing redundant overlaps keeps layout geometry clean.',
  },
  DFM_POUR_ONLY_STUB: {
    label: 'ベタ内の配線終端',
    description: '配線端がベタだけに接続されています。意図した補強配線か確認してください。',
    enLabel: 'Trace ending in a pour',
    enDescription: 'Check that the trace ending in copper is intentional reinforcement.',
  },
  DFM_POUR_NECK: {
    label: '銅箔のくびれ',
    description: '指定幅の銅箔を通せない部分で接続先が分かれます。ピンは接続先の一例です。周辺のベタと配線を確認してください。',
    enLabel: 'Narrow copper neck',
    enDescription: 'The minimum-width probe separates groups of pads or vias. The marker identifies an affected anchor. Check nearby pours and traces.',
  },
  DFM_SINGLE_LAYER_VIA: {
    label: '接続層が不足したビア',
    description: 'ビアの両端に同じネットの導体があるか確認してください。積層ビアは各区間を確認します。',
    enLabel: 'Via with fewer than two connected layers',
    enDescription: 'Check same-net copper on both ends of each via span.',
  },
  DFM_DANGLING_TRACE: {
    label: '接続先のない配線端',
    description: '同じネットの接続先まで延ばすか、余分な引き出しを取り除いてください。',
    enLabel: 'Dangling trace end',
    enDescription: 'Connect the open end to its destination or trim the unused stub.',
  },
  BOARD_REDUNDANT_TRACE: {
    label: '他の配線に含まれる配線',
    description: '同一ネットで重なる区間を確認し、分岐と端点の接続を保ちながら整理してください。',
    enLabel: 'Redundant trace',
    enDescription: 'Check overlapping segments and preserve branch and endpoint connections when trimming.',
  },
  MFG_HDI_STACKUP_REQUIRED: {
    label: 'HDI 積層条件が未設定です',
    description: '設計ルールでENIG積層条件を指定するか、ENIG仕上げの積層表を登録してください。',
    enLabel: 'HDI stackup required',
    enDescription: 'Specify ENIG build-up requirements or supply an ENIG stackup.',
  },
  MFG_HDI_VIA_PROCESS: {
    label: 'HDI ビアの層間構成',
    description: '層間ごとの穴数と充填条件を表示します。',
    enLabel: 'HDI via process review',
    enDescription: 'Verify via spans, drills and filling with the fabricator.',
  },
  DFM_VIA_IN_PAD_TOLERANCE: {
    label: 'パッド内ビアの穴端余裕不足', enLabel: 'Insufficient via-in-pad margin',
    description: '公差を含めると穴がパッドからはみ出します。穴位置とパッド寸法を見直してください。',
    enDescription: 'Check drill position and pad size against the radial budget.',
  },
  DFM_VIA_IN_PAD_PROCESS: {
    label: 'パッド内ビア工程の確認',
    description: 'レーザービアは銅充填・平坦化、その他のビアは樹脂充填・銅キャップの工程記録を確認してください。',
    enLabel: 'Via-in-pad process unconfirmed',
    enDescription: 'Check copper filling and planarization for laser vias or epoxy filling and copper capping for other vias.',
  },
  DFM_VIA_TO_PAD: {
    label: 'ビア〜パッド間隔',
    description: 'ビア穴端と隣接 SMD パッド間の余裕が製造・実装推奨値より狭くなっています。',
    enLabel: 'Via-to-pad clearance',
    enDescription: 'Spacing between via hole edge and adjacent SMD pad is below recommended fabrication/assembly clearance.',
  },
  DFM_THT_TO_SMD: {
    label: 'THT〜SMD パッド間隔',
    description: 'スルーホールと SMD パッド間の距離です。手はんだ／リフロー混在時の参考距離として通知されます。',
    enLabel: 'THT-to-SMD pad spacing',
    enDescription: 'Distance between through-hole and SMD pads. Reported for reference when mixing reflow and hand soldering.',
  },
  DFM_SILK_WIDTH: {
    label: 'シルク線幅不足',
    description: 'シルク印刷の最小線幅を下回っています。かすれ防止のため太くすることを推奨します。',
    enLabel: 'Silkscreen width below minimum',
    enDescription: 'Silkscreen stroke width is below the minimum recommended width and may break or fade during printing.',
  },
  DFM_SILK_PAD: {
    label: 'シルク〜パッド間隔不足',
    description: 'シルク文字や枠線が銅箔パッドに近接・重複しています。印刷欠けや実装性低下の恐れがあります。',
    enLabel: 'Silkscreen-to-pad clearance',
    enDescription: 'Silkscreen text or outline is too close to or overlaps a copper pad, risking clipped legend or solderability issues.',
  },
  DFM_SILK_HOLE: {
    label: 'シルク〜穴間隔不足',
    description: 'シルク印刷がドリル穴またはパッド穴に近接・重なっています。穴縁で文字が切れる恐れがあります。',
    enLabel: 'Silkscreen-to-hole clearance',
    enDescription: 'Silkscreen printing is close to or overlaps a drill or pad hole, which may clip legends at the hole edge.',
  },
  DFM_CHECKS_DISABLED: {
    label: '製造チェック無効',
    description: '設計ルールの製造チェックが無効化されています。',
    enLabel: 'Manufacturing checks disabled',
    enDescription: 'DFM manufacturing checks are currently disabled in Design Rules.',
  },
  BOARD_COPPER_SHORT: {
    label: '銅箔ショート',
    description: '異なるネットの銅箔同士が最小間隔を下回っているか短絡しています。配線修正が必要です。',
    enLabel: 'Copper short',
    enDescription: 'Copper on different nets shorts or falls below minimum electrical clearance. Routing correction is required.',
  },
  BOARD_COPPER_CLEARANCE: {
    label: '銅箔クリアランス不足',
    description: '異なるネットの配線・銅箔間のクリアランスが設計ルール未満です。',
    enLabel: 'Copper clearance violation',
    enDescription: 'Clearance between traces or copper on different nets is below the design rule minimum.',
  },
  BOARD_TRACE_PAD_CLEARANCE: {
    label: '配線〜パッド間隔不足',
    description: '異なるネットの配線とパッドのクリアランスが設計ルール未満です。',
    enLabel: 'Trace-to-pad clearance',
    enDescription: 'Clearance between a trace and a different-net pad is below the design rule minimum.',
  },
  BOARD_VIA_SHORT: {
    label: 'ビアショート',
    description: '異なるネットのビアと配線・銅箔が短絡しています。',
    enLabel: 'Via short',
    enDescription: 'A via shorts to a trace or copper region on a different net.',
  },
  BOARD_VIA_TRACK_CLEARANCE: {
    label: 'ビア〜配線間隔不足',
    description: 'ビアと別ネット配線の間隔が設計ルール未満です。',
    enLabel: 'Via-to-trace clearance',
    enDescription: 'Clearance between a via and a different-net trace is below the design rule minimum.',
  },
  BOARD_VIA_PAD_SHORT: {
    label: 'ビア〜パッドショート',
    description: 'ビアと別ネットパッドが短絡しています。',
    enLabel: 'Via-to-pad short',
    enDescription: 'A via shorts to a pad on a different net.',
  },
  BOARD_VIA_PAD_CLEARANCE: {
    label: 'ビア〜パッド間隔不足',
    description: 'ビアと別ネットパッド間の間隔が設計ルールまたは実装推奨値未満です。',
    enLabel: 'Via-to-pad clearance violation',
    enDescription: 'Clearance between a via and a different-net pad is below the design rule or assembly minimum.',
  },
  BOARD_VIA_VIA_OVERLAP: {
    label: 'ビア重複',
    description: '同一座標または極近接位置にビアが重複しています。',
    enLabel: 'Overlapping vias',
    enDescription: 'Multiple vias overlap at the same or nearly identical coordinates.',
  },
  BOARD_NET_UNROUTED: {
    label: '未配線ネット',
    description: 'ラッツネストが残っている未接続パッドが存在します。',
    enLabel: 'Unrouted net',
    enDescription: 'One or more pads on this net remain unconnected (ratsnest incomplete).',
  },
  BOARD_PART_OVERLAP: {
    label: '部品コートヤード重なり',
    description: '部品同士の配置領域（コートヤード）が重なっており、実装時に干渉する恐れがあります。',
    enLabel: 'Component courtyard overlap',
    enDescription: 'Component courtyards overlap, which may cause mechanical or assembly interference.',
  },
  BOARD_ZONE_CLEARANCE: {
    label: 'ベタ〜クリアランス不足',
    description: '銅ベタ（ゾーン）と他オブジェクトの間隔が設定ルール未満です。',
    enLabel: 'Zone clearance violation',
    enDescription: 'Clearance between a copper pour zone and another object is below the configured design rule.',
  },
  BOARD_DIFF_PAIR_SPACING: {
    label: '差動ペア間隔異常',
    description: '差動ペアの線間ギャップが制約ルールから外れています。',
    enLabel: 'Differential pair spacing',
    enDescription: 'Differential pair trace-to-trace gap falls outside the configured constraint.',
  },
  BOARD_KEEPOUT_VIOLATION: {
    label: 'キープアウト侵害',
    description: '禁止領域（キープアウト）内に配線や部品が入っています。',
    enLabel: 'Keepout violation',
    enDescription: 'A trace, via, or component enters a keepout area.',
  },
  BOARD_HOLE_CLEARANCE: {
    label: '穴〜銅箔クリアランス不足',
    description: 'ドリル穴と周囲銅箔のクリアランスが不足しています。',
    enLabel: 'Hole-to-copper clearance',
    enDescription: 'Clearance between a drill hole and nearby copper is below the minimum requirement.',
  },
  BOARD_VIA_SIZE_RULE: {
    label: 'ビア径・穴径ルール外',
    description: 'ビアの外径・穴径が設計ルールの最小値を下回っています。',
    enLabel: 'Via diameter/drill rule',
    enDescription: 'Via pad diameter or drill size is smaller than the minimum design rule.',
  },
  BOARD_PTH_ANNULAR_WIDTH: {
    label: 'PTH ランド環状幅不足',
    description: 'スルーホールパッドの環状幅（アニュラリング）がルール未満です。',
    enLabel: 'PTH annular ring below rule',
    enDescription: 'Plated through-hole pad annular ring width is below the design rule minimum.',
  },
  PTH_ANNULAR_RING: {
    label: 'PTH ランド環状幅',
    description: 'スルーホールパッドの銅箔リング幅が製造推奨基準より狭くなっています。',
    enLabel: 'PTH annular ring',
    enDescription: 'Plated through-hole pad copper annular ring is narrower than recommended for fabrication.',
  },
  DFM_PTH_ANNULAR_RING: {
    label: 'PTH ランド環状幅',
    description: 'スルーホールパッドの銅箔リング幅が製造推奨基準より狭くなっています。',
    enLabel: 'PTH annular ring',
    enDescription: 'Plated through-hole pad copper annular ring is narrower than recommended for fabrication.',
  },
  BOARD_SILK_EDGE: {
    label: 'シルク〜基板端干渉',
    description: 'シルクが基板外形線に近接・はみ出しています。',
    enLabel: 'Silkscreen near board edge',
    enDescription: 'Silkscreen printing is too close to or crosses the board outline.',
  },
  BOARD_SILK_MASK_CLEARANCE: {
    label: 'シルク〜レジスト開口干渉',
    description: 'シルクがソルダーマスク開口部に重なっています。',
    enLabel: 'Silkscreen over mask opening',
    enDescription: 'Silkscreen overlaps a solder mask opening.',
  },
  BOARD_SILK_HOLE_CLEARANCE: {
    label: 'シルク〜穴クリアランス不足',
    description: 'シルクと穴の間隔が不足しています。',
    enLabel: 'Silkscreen-to-hole clearance',
    enDescription: 'Clearance between silkscreen and a drill hole is below minimum.',
  },
  BOARD_COMPONENT_HEIGHT: {
    label: '部品高さ超過',
    description: '機械的高さ制限エリアの上限を超えている部品があります。',
    enLabel: 'Component height exceeded',
    enDescription: 'A component exceeds the maximum height allowed in a mechanical keepout zone.',
  },
  BOARD_COMPONENT_HEIGHT_UNVERIFIED: {
    label: '部品高さ未検証',
    description: '3D モデルまたは部品高さ情報が未確認のため高さチェックを行えません。',
    enLabel: 'Component height unverified',
    enDescription: '3D model or component height metadata is missing, so height clearance cannot be verified.',
  },
  BOARD_PLACEMENT_GROUP_SPREAD: {
    label: '配置グループ分散超過',
    description: '同一配置グループ内の部品が指定範囲以上に離れています。',
    enLabel: 'Placement group spread exceeded',
    enDescription: 'Parts in the same placement group are spread farther apart than the configured limit.',
  },
  MFG_PTH_DRILL_UNSUPPORTED: {
    label: '非対応ドリル形状',
    description: '出力できない長穴・特殊穴定義が含まれています。',
    enLabel: 'Unsupported drill shape',
    enDescription: 'Contains a slot or drill hole shape that cannot be exported safely.',
  },
  MFG_IMPORT_INCOMPLETE: {
    label: 'インポート未復元要素',
    description: 'インポート時に完全再現できなかった要素があります。',
    enLabel: 'Incomplete import element',
    enDescription: 'Contains elements that were not fully restored during project import.',
  },
  MFG_IMPORTED_ZONE_FILL_STALE: {
    label: 'ベタ塗り未更新',
    description: '配線や部品変更後に銅ベタが再充填されていません。',
    enLabel: 'Stale zone fill',
    enDescription: 'Copper zone fill is out of date after trace or component edits.',
  },
  MFG_IMPORTED_ZONE_FILL_INVALID: {
    label: 'ベタ塗り破損',
    description: 'インポートされたベタ塗り形状が無効です。再充填してください。',
    enLabel: 'Invalid zone fill',
    enDescription: 'Imported copper zone fill geometry is invalid; refill the zone.',
  },
  MFG_IMPORTED_ZONE_UNFILLED: {
    label: 'ベタ塗り未実行',
    description: '枠線のみの未充填ゾーンが存在します。',
    enLabel: 'Unfilled zone',
    enDescription: 'An outline-only zone exists without poured copper fill.',
  },
};

export function drcCodeMeta(code: string, language: Language = 'ja'): { label: string; description?: string } {
  const entry = DRC_CODE_META[code];
  if (!entry) return { label: code.replace(/^(DRC_|BOARD_|DFM_|MFG_)/, '') };
  return language === 'en'
    ? { label: entry.enLabel, description: entry.enDescription }
    : { label: entry.label, description: entry.description };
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
            metric: language === 'en' ? `< ${width} mm · ${groups.length} groups` : `${width} mm未満 · ${groups.length}群`,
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
        metric: language === 'en' ? `${Number(m[3]).toFixed(1)}° off` : `${Number(m[3]).toFixed(1)}° ずれ`,
      };
    }
  }

  if (issue.code === 'DFM_SHORT_SEGMENT') {
    const m = msg.match(/^Trace (\S+) on (\S+) is ([0-9.]+) mm long; house rule requires >= ([0-9.]+) mm/);
    if (m) {
      return {
        target: readableTraceTarget(m[1], loc?.net_name),
        sub: language === 'en' ? `${shortLayer(m[2])} · min ${m[4]} mm` : `${shortLayer(m[2])} · 基準 ${m[4]} mm`,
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
        metric: language === 'en' ? `${Number(m[3]).toFixed(2)} mm overlap` : `${Number(m[3]).toFixed(2)} mm 重複`,
      };
    }
  }

  if (issue.code === 'BOARD_PART_OVERLAP') {
    const m = msg.match(/^Footprints (\S+) and (\S+) overlap$/);
    if (m) {
      return { target: `${m[1]} ↔ ${m[2]}`, metric: language === 'en' ? 'overlap' : '重なり' };
    }
  }

  if (issue.code === 'BOARD_NET_UNROUTED') {
    return {
      target: loc?.net_name?.trim() || msg.match(/^Net (.+) is not fully routed/)?.[1] || msg.replace(/^Net\s+/i, ''),
      metric: language === 'en' ? 'unrouted' : '未配線',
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
  const ja = language === 'ja';
  const partial = descriptor?.actual_value === 'partial' || issue.message.includes('partially overlaps');
  if (partial) return { key:'partial', label:ja ? 'パッド端にビア穴が部分重複' : 'Partial via overlap at pad edge',
    hint:ja ? 'ビア位置とパッド形状を個別に確認してください。工程の一括承認は適用されません。' : 'Review placement individually. Process-wide approval does not cover this overlap.' };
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
    if (!eligible || !stack) return {key:'individual', label:ja ? 'パッド内ビアの個別確認' : 'Individual via review'};
    const drill = spec?.drill_mm ?? via.drill / 10;
    const land = spec?.land_mm ?? via.diameter / 10;
    const laser = stack.kind === 'micro';
    const process = laser ? (ja ? '銅充填・平坦化' : 'Copper fill and planarization')
      : (ja ? '樹脂充填・銅キャップ' : 'Epoxy fill and copper cap');
    const has = (field: string) => req.some(r => r.field === field && r.actual_value);
    const status = spec?.planned && issue.severity === 'info' ? (ja ? '設計適合' : 'Design pass')
      : has('dfm_process_approval') ? (ja ? '製造確認済み' : 'Qualified')
      : has('dfm_owner_process_acceptance') ? (ja ? '設計者承認・製造未確認' : 'Owner accepted, supplier unverified')
      : (ja ? '工程未確認' : 'Unconfirmed');
    const span = shortLayer(stack.start_layer) + '–' + shortLayer(stack.end_layer);
    const scope = req.find(r => r.field === 'dfm_process_scope')?.required_value;
    // Keep the expanded group stable across language changes.
    const state = spec?.planned && issue.severity === 'info' ? 'planned' : has('dfm_process_approval') ? 'approved'
      : has('dfm_owner_process_acceptance') ? 'owner' : 'unconfirmed';
    const key = JSON.stringify([state, drill, land, stack, spec?.side, scope, issue.severity]);
    const label = `${process} · ${span} · ${status}`;
    const hint = ja ? `穴径 ${drill} mm、ランド径 ${land} mm。同じ工程をまとめています。展開して各位置を確認できます。`
      : `Drill ${drill} mm, land ${land} mm. Expand to inspect every site.`;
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
