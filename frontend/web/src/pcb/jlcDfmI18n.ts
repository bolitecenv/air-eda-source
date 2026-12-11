import type { Language } from '../common/language';

export const JLCDFM_CATEGORY_IDS = [
  'trace_spacing',
  'trace_width',
  'pad_spacing',
  'pth_trace',
  'annular_ring',
  'tht_smd',
  'via_pad',
  'mask_bridge',
  'mask_trace',
  'mask_segments',
  'negative_mask',
  'silk_pad',
  'silk_hole',
  'silk_width',
  'slot_width',
  'pth_spacing',
  'via_pth',
  'trace_edge',
  'pad_edge',
  'acute_corner',
  'bga_pad',
  'via_in_pad',
  'fiducial',
  'dangling_trace',
  'dangling_via',
  'missing_pth',
  'short_slot',
] as const;

export const JLCDFM_REPORT_NOTES_JA = [
  '比較値はJLCPCBの製造最小値・発注承認とは異なります。製造判定とPOFV確認は独立して保持します。',
  'Danger/Warning/Goodは実画面の閾値。JLCDFMの非公開な対象認識・重複排除まで同一ではありません。',
  '各項目/層で低い値から50件を表示し、表示件数と計測件数を分けます。未対応を合格0件として扱いません。',
  'JLCDFMでは同一Gerberの再解析で同距離候補の表示順・上限内の採用対象が変わる例を確認。判定・距離・対象認識・表示選択を分けて照合し、同値候補は省略分も確認できます。',
  '近傍距離は比較側の検索範囲です。範囲外や内層を合格とみなさず、電気DRCで別途検査します。',
  '既存の64ケース・64件表示上限試験に加え、配線・穴・レジスト・シルク96条件をJLCDFMで解析。配線間隔0.254 mmの除外、線幅/環状幅の境界包含、丸銅箔の側面/角認識を校正。全項目の一致を意味しません。',
  'ランド間隔は追加39条件で対象の有無・判定・距離を照合。0.40mmを含み0.45mmを除く範囲まで観察し、ビア銅箔と重複フラッシュ、同層の測定経路を遮る銅箔を比較に反映。厳密な検索境界と一般の複合形状認識は未確定です。',
  '穴間隔・シルク対穴の閾値ちょうどには未一致が残ります。丸め表示だけから内部距離や境界判定を断定しません。環状幅の検索上限と一般的な斜め方向の丸銅箔認識も近似です。',
  '合成/任意図形の開口はJLCDFMの物体認識と未照合。参考距離候補はDanger/Warning/Goodや製造ブロックへ加算しません。未検証は合格でも修正必須でもありません。',
] as const;

const EN_CATEGORIES: Record<string, { label: string; note: string }> = {
  trace_spacing: {
    label: 'Trace spacing',
    note: 'Parallel outer-layer traces, calibrated against synthetic tests for stroke direction, SMD pad touch, 45-degree junctions, occluded faces, and 90-degree via entries. Approximations may remain for untested widths or tie-breaking.',
  },
  trace_width: {
    label: 'Trace width',
    note: 'Merged outer-layer traces. Synthetic tests verified that exact 4/5 mil boundary widths fall into the lower band.',
  },
  pad_spacing: {
    label: 'Pad spacing',
    note: 'Outer-layer component lands and via copper, excluding duplicate flashes and pairs blocked by intervening copper. Observed window covers 0.40 mm included and 0.45 mm excluded; exact search boundary for general shapes is unverified.',
  },
  pth_trace: {
    label: 'PTH to trace',
    note: 'Outer-layer clearance from via or component PTH hole edges to adjacent trace copper, excluding normal hole connections.',
  },
  annular_ring: {
    label: 'Annular ring',
    note: 'General 4/6 mil comparison band with inclusive lower bounds (0.20 mm shown, 0.30 mm excluded; exact search cap unverified). Distinct from fabrication minimum limits.',
  },
  tht_smd: {
    label: 'THT to SMD',
    note: 'Distance between round PTH holes and SMD pad copper edges (slotted holes not matched). Boundaries reflect on-screen display precision.',
  },
  via_pad: {
    label: 'Via to pad',
    note: 'Distance from via hole edge to pad-derived mask opening edge. Process confirmation for holes inside pads is managed in Design Rules (DRC).',
  },
  mask_bridge: {
    label: 'Solder mask bridge',
    note: 'Minimum web spacing between distinct synthesized solder mask opening regions.',
  },
  mask_trace: {
    label: 'Mask opening to trace',
    note: 'Verified round-corner/oblong mask openings to parallel trace sides and round copper. Does not suppress by net name; approximations remain for short wide segments.',
  },
  mask_segments: {
    label: 'Multi-segment mask opening',
    note: 'Geometric complexity of explicit polygon solder mask openings. Pad macro recognition may differ from JLCDFM.',
  },
  negative_mask: {
    label: 'Negative mask expansion',
    note: 'Checks that solder mask openings enclose their pads by generation rules (1:1 openings are not flagged as negative expansion; external 0 mm rounding warnings are not replicated).',
  },
  silk_pad: {
    label: 'Silkscreen to pad',
    note: 'Clearance between final exported silkscreen strokes and actual pad geometry.',
  },
  silk_hole: {
    label: 'Silkscreen to hole',
    note: 'Clearance between final exported silkscreen strokes and round or slotted drill hole outlines.',
  },
  silk_width: {
    label: 'Silkscreen width',
    note: 'Final silkscreen strokes after pad/mask clipping. Exact 4/6 mil boundary widths fall into the lower band.',
  },
  slot_width: {
    label: 'Plated slot width',
    note: 'Minor width of plated slots. Comparison metric distinct from JLCPCB multi-layer 0.35 mm minimum fabrication limit.',
  },
  pth_spacing: {
    label: 'PTH hole spacing',
    note: 'Spacing between component round and slotted PTH holes (separate from via-to-via drill spacing DRC).',
  },
  via_pth: {
    label: 'Via to PTH hole',
    note: 'Hole-edge spacing between vias and component PTH holes without conflating the two.',
  },
  trace_edge: {
    label: 'Trace to board edge',
    note: 'Clearance between outer-layer copper edges and the physical board outline.',
  },
  pad_edge: {
    label: 'Pad to board edge',
    note: 'Clearance between actual pad contours and the physical board outline.',
  },
  acute_corner: {
    label: 'Acute angles',
    note: 'JLCDFM-specific recognition on final merged copper is not supported here. Acute-angle checks remain in Design Rules (DRC).',
  },
  bga_pad: {
    label: 'BGA pads',
    note: 'Package recognition and JLCDFM-specific BGA advisory criteria are unverified.',
  },
  via_in_pad: {
    label: 'Via in pad',
    note: 'JLCDFM object recognition is unverified. Keep POFV process confirmation in Design Rules (DRC).',
  },
  fiducial: {
    label: 'Fiducials',
    note: 'JLCDFM-specific fiducial recognition rules are unverified.',
  },
  dangling_trace: {
    label: 'Dangling traces',
    note: 'JLCDFM-specific primitive connectivity rules are not supported here. Electrical DRC runs independently.',
  },
  dangling_via: {
    label: 'Dangling vias',
    note: 'Uses connected-layer count from Design Rules (DRC); JLCDFM-compatible recognition is unverified.',
  },
  missing_pth: {
    label: 'Missing PTH',
    note: 'Gerber pad-to-drill matching is not supported here. Existing drill export gates remain enforced.',
  },
  short_slot: {
    label: 'Short slots',
    note: 'JLCDFM-specific short-slot criteria are unverified; slot width banding is supported.',
  },
};

const EN_REFERENCE_CHECKS: Record<string, { label: string; note: string }> = {
  mask_region_clearance: {
    label: 'Unverified mask opening to trace gap',
    note: 'Geometric candidates between composite/arbitrary mask openings and traces. Not matched against JLCDFM findings and not counted toward failures, pass proof, or automatic rerouting.',
  },
};

const EN_REPORT_NOTES = new Map<string, string>([
  [
    JLCDFM_REPORT_NOTES_JA[0],
    'Comparison thresholds differ from JLCPCB fabrication minimums and order sign-off. Design Rule checks (DRC) and POFV confirmation remain independent.',
  ],
  [
    JLCDFM_REPORT_NOTES_JA[1],
    'Danger/Warning/Good thresholds reflect observed UI bands and may differ from JLCDFM proprietary object recognition and deduplication.',
  ],
  [
    JLCDFM_REPORT_NOTES_JA[2],
    'Up to 50 smallest values per category/layer are displayed while tracking full measured counts. Unsupported checks are never treated as 0-issue passes.',
  ],
  [
    JLCDFM_REPORT_NOTES_JA[3],
    'JLCDFM can reorder equal-distance candidates across re-runs of the same Gerber. Use the tie-candidate section to inspect omitted equal-value items.',
  ],
  [
    JLCDFM_REPORT_NOTES_JA[4],
    'Search radii limit comparison candidates only; items outside the radius or on inner layers are checked independently by electrical DRC.',
  ],
  [
    JLCDFM_REPORT_NOTES_JA[5],
    'Calibrated against 64 baseline cases and 96 trace/hole/mask/silk conditions (including 0.254 mm trace-spacing cutoff and inclusive width/ring bounds). Does not imply full parity on every rule.',
  ],
  [
    JLCDFM_REPORT_NOTES_JA[6],
    'Pad spacing calibrated across 39 conditions (0.40 mm included, 0.45 mm excluded), reflecting via copper, duplicate flashes, and intervening copper; exact bounds for arbitrary compound shapes remain approximate.',
  ],
  [
    JLCDFM_REPORT_NOTES_JA[7],
    'Exact-threshold mismatches may remain on hole spacing and silk-to-hole checks; annular ring search caps and diagonal round-copper handling are approximate.',
  ],
  [
    JLCDFM_REPORT_NOTES_JA[8],
    'Composite or arbitrary mask openings are unverified against JLCDFM object recognition. Reference candidates do not add to Danger/Warning/Good counts or fabrication blocks.',
  ],
]);

export function jlcDfmGroups(language: Language): Array<{ id: string; label: string; sub?: string }> {
  if (language === 'en') {
    return [
      { id: 'routing', label: 'Signal & Pads' },
      { id: 'drill', label: 'Drill & Holes' },
      { id: 'mask', label: 'Solder Mask' },
      { id: 'silk', label: 'Silkscreen' },
    ];
  }
  return [
    { id: 'routing', label: '配線・ランド', sub: 'Signal & Pads' },
    { id: 'drill', label: 'ドリル・穴', sub: 'Drill & Holes' },
    { id: 'mask', label: 'ソルダーマスク', sub: 'Solder Mask' },
    { id: 'silk', label: 'シルクスクリーン', sub: 'Silkscreen' },
  ];
}

export function localizeDfmCategory<T extends { id: string; label: string; note: string }>(
  category: T,
  language: Language,
): T {
  if (language !== 'en') return category;
  const translated = EN_CATEGORIES[category.id];
  return translated ? { ...category, label: translated.label, note: translated.note } : category;
}

export function localizeDfmReferenceCheck<T extends { id: string; label: string; note: string }>(
  check: T,
  language: Language,
): T {
  if (language !== 'en') return check;
  const translated = EN_REFERENCE_CHECKS[check.id];
  return translated ? { ...check, label: translated.label, note: translated.note } : check;
}

export function localizeDfmReportNote(note: string, language: Language): string {
  if (language !== 'en') return note;
  return EN_REPORT_NOTES.get(note) ?? note;
}
