import type { Language } from './messages';
import { diagnosticPatterns, schematicChecks } from './diagnosticCatalog';

type Issue = { code: string; message: string; hint?: string | null };
const byCode = new Map<string, { parts: string[]; ja: string }[]>();
for (const [code, source, ja] of diagnosticPatterns) {
  const patterns = byCode.get(code) ?? [];
  patterns.push({ parts: source.split('{}'), ja });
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
const terms = new Map(
  Object.entries({
    top: '表面',
    bottom: '裏面',
    'no bounded 3D model': '外形寸法を取得できる3Dモデルがありません',
    'only a declared body height is known, not how far the leads reach':
      '本体の高さのみ登録され、リードの突出量が不明です',
    DFM_MASK_POUR_CLEARANCE: 'レジスト開口とベタの間隔',
    'Mask opening to pour edge': 'レジスト開口とベタの間隔',
    DFM_VIA_TO_PAD: 'ビア穴とパッドの間隔',
    DFM_THT_TO_SMD: '挿入部品と表面実装パッドの間隔',
    DFM_SILK_HOLE: 'シルクと穴の間隔',
    DFM_SILK_PAD: 'シルクとパッドの間隔',
    DFM_SILK_WIDTH: 'シルク線幅',
    'Trace edge spacing': '配線端間隔',
    'Trace to pad copper spacing': '配線とパッドの間隔',
    'Pad copper spacing': 'パッド間隔',
    'Via annulus to pad copper spacing': 'ビアランドとパッドの間隔',
    'Silkscreen to copper pad': 'シルクとパッドの間隔',
    'Silkscreen to physical hole': 'シルクと穴の間隔',
    'Silkscreen width': 'シルク線幅',
    'Via drill edge to SMD copper edge': 'ビア穴と表面実装パッドの間隔',
    'THT to SMD copper edge': '挿入部品と表面実装パッドの間隔',
    front: '表面',
    back: '裏面',
    Front: '表面',
    Back: '裏面',
    'no LCSC ID': 'LCSC番号なし',
    package_heuristic: 'パッケージからの推定値',
    lcsc_override: 'LCSC指定値',
    true: 'あり',
    false: 'なし',
    Danger: '危険',
    Warning: '警告',
    Good: '良好',
    above: '上限超過',
    below: '下限未満',
    partial: '穴の部分的な重なり',
    net: 'ネットの不一致',
    treatment: '充填・キャップ',
    tolerance: '穴位置の公差',
    copper_filled_planarized: '銅充填・平坦化',
    epoxy_filled_capped: '樹脂充填・銅キャップ',
    via: 'ビア',
    trace: '配線',
    pad: 'パッド',
    zone: 'ベタ',
    diameter: '外径',
    drill: '穴径',
  }),
);
function translatePattern(code: string, raw: string) {
  const rules = byCode.get(code);
  if (!rules) return;
  for (const { parts, ja } of rules) {
    const args = capture(parts, raw);
    if (!args) continue;
    const term = (i: number) => {
      args[i] = terms.get(args[i]) ?? args[i];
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
          `${span} ${total}個（充填・キャップ済み${filled}個${depth ? `、深さ ${depth} mm、アスペクト比 ${ratio}:1` : ''}）`,
      );
    }
    if (code === 'BOARD_HOLE_CLEARANCE') {
      term(0);
      term(3);
    }
    return ja.replace(/\$(\d+)/g, (_, index) => args[Number(index) - 1]);
  }
}

export function diagnosticMessage(issue: Issue, language: Language) {
  return language === 'ja' ? (translatePattern(issue.code, issue.message) ?? issue.message) : issue.message;
}
export function diagnosticHint(issue: Issue, language: Language, advice?: string) {
  if (language !== 'ja') return issue.hint || advice;
  if (issue.hint?.startsWith('Optional layout/assembly review.'))
    return '配置・実装上の推奨事項です。これだけでは基板製造を妨げません。電気的な間隔、穴、パッド内ビアの工程は別に検査します。';
  if (issue.hint?.startsWith('Confirm copper filling, planarization'))
    return 'レーザービアと積層構成に対して、銅充填、平坦化、ENIG、隣接ランドとの間隔を確認してください。';
  if (issue.hint?.startsWith('Confirm epoxy filling'))
    return '製造注文時に樹脂充填、平坦化、銅キャップを確認してください。テント処理だけでは代替できません。';
  if (issue.code === 'MFG_HDI_VIA_PROCESS')
    return '層ペアごとに個別のExcellonファイルがあります。積層構成と充填条件を提出資料に含めてください。';
  return (
    (issue.hint && translatePattern(issue.code, issue.hint)) ||
    schematicChecks[issue.code]?.[2] ||
    advice ||
    issue.hint ||
    undefined
  );
}
export function schematicCheckLabel(code: string, language: Language) {
  return (
    schematicChecks[code]?.[language === 'ja' ? 0 : 1] ??
    code.replace(/^(ERC|DRC|HIER|SCH)_/, '').replace(/_/g, ' ')
  );
}
export function diagnosticSeverity(value: string | undefined, language: Language) {
  if (!value) return '';
  if (language !== 'ja') return value;
  return value === 'error' ? 'エラー' : value === 'warning' ? '警告' : value === 'info' ? '参考' : value;
}
