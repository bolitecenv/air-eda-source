import { localText } from '../common/catalog';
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

export function jlcDfmGroups(language: Language): Array<{ id: string; label: string; sub?: string }> {
  return [
    { id: 'routing', label: localText(language, 'ui.dfmRouting') },
    { id: 'drill', label: localText(language, 'ui.dfmDrill') },
    { id: 'mask', label: localText(language, 'ui.dfmMask') },
    { id: 'silk', label: localText(language, 'ui.dfmSilk') },
  ];
}

export function localizeDfmCategory<T extends { id: string; label: string; note: string }>(
  category: T,
  language: Language,
): T {
  if (language === 'ja') return category;
  const translated = JLCDFM_CATEGORY_IDS.some((id) => id === category.id);
  return translated
    ? {
        ...category,
        label: localText(language, 'dfm.' + category.id),
        note: localText(language, 'dfmNote.' + category.id),
      }
    : category;
}

export function localizeDfmReferenceCheck<T extends { id: string; label: string; note: string }>(
  check: T,
  language: Language,
): T {
  if (language === 'ja') return check;
  const translated = check.id === 'mask_region_clearance';
  return translated
    ? { ...check, label: localText(language, 'dfm.' + check.id), note: localText(language, 'dfmNote.' + check.id) }
    : check;
}

export function localizeDfmReportNote(note: string, language: Language): string {
  const index = JLCDFM_REPORT_NOTES_JA.findIndex((value) => value === note);
  return index < 0 ? note : localText(language, 'report.' + index);
}
