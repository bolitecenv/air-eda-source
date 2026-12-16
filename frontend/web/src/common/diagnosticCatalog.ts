// Codes and English templates come from core-rs validation, the sheet checker
// and board-engine-rs. Numbered substitutions retain the original design data.
export type DiagnosticMeta = readonly [ja: string, en: string, advice: string];
export const schematicChecks: Record<string, DiagnosticMeta> = {
  HIER_EXPANSION_MODULE_REFERENCE_MISSING: [
    '参照先モジュールなし',
    'Missing module reference',
    '参照先のモジュールを復元するか参照を修正してください。',
  ],
  HIER_EXPANSION_RECURSIVE_INSTANCE: [
    '階層の循環参照',
    'Recursive instance',
    '上位モジュールを参照している箇所を修正してください。',
  ],
  HIER_EXPANSION_DUPLICATE_COMPONENT_PATH: [
    '部品パスの重複',
    'Duplicate component path',
    '階層内で部品を一意に識別できるようにしてください。',
  ],
  HIER_EXPANSION_INVALID_COMPONENT_PATH: [
    '部品パスが無効',
    'Invalid component path',
    '部品と階層の識別子を確認してください。',
  ],
  ERC_DUPLICATE_REFDES: [
    'リファレンスの重複',
    'Duplicate reference',
    '部品ごとに異なるリファレンスを割り当ててください。',
  ],
  ERC_SINGLE_PIN_NET: [
    '単一ピンのネット',
    'Single-pin net',
    '別のピンを接続するか、不要なネットを削除してください。',
  ],
  ERC_NO_CONNECT_CONNECTED: [
    '未接続マークと接続の矛盾',
    'Connected no-connect pin',
    '意図した接続であれば未接続マークを外してください。',
  ],
  ERC_UNKNOWN_PIN_CONNECTION: [
    '存在しないピンへの接続',
    'Unknown pin',
    '現在のシンボルのピン番号と接続先を照合してください。',
  ],
  ERC_UNCONNECTED_PIN: [
    '未接続ピン',
    'Unconnected pin',
    '配線するか、意図的に使わないピンには未接続マークを付けてください。',
  ],
  ERC_UNCONNECTED_COMPONENT: [
    '未接続部品',
    'Unconnected component',
    '部品のピンとネットの接続を確認してください。',
  ],
  ERC_POWER_NET_MISSING: [
    '電源ネットが見つかりません',
    'No power net detected',
    '電源が必要な回路では、電源とGNDの接続を確認してください。',
  ],
  DRC_COMPONENT_FOOTPRINT_MISSING: [
    'フットプリント未割り当て',
    'Missing footprint',
    '部品のパッケージに合うフットプリントを選択してください。',
  ],
  DRC_DUPLICATE_PIN_IN_NET: [
    '同一ピンの重複',
    'Duplicate pin in net',
    '同一ネット内で重複しているピンの参照を取り除いてください。',
  ],
  DRC_UNKNOWN_COMPONENT_PIN: [
    '不明な部品のピン',
    'Unknown component pin',
    'ピンが参照する部品IDを確認してください。',
  ],
  DRC_PIN_ASSIGNED_MULTIPLE_NETS: [
    'ピンの複数ネット割り当て',
    'Pin assigned to multiple nets',
    'ネットを分割するか、ピンの割り当てを修正してください。',
  ],
  HIER_TOP_MODULE_MISSING: [
    '最上位モジュールがありません',
    'Missing top module',
    '最上位として指定したモジュールの定義を確認してください。',
  ],
  HIER_DUPLICATE_PORT_ID: [
    'ポートIDの重複',
    'Duplicate port ID',
    '同じモジュール内で異なるポートIDを指定してください。',
  ],
  HIER_UNCONNECTED_REQUIRED_PORT: [
    '必須ポートの未接続',
    'Unconnected required port',
    '親子シートで必須ポートの接続を確認してください。',
  ],
  HIER_DUPLICATE_INSTANCE_REFDES: [
    'モジュール番号の重複',
    'Duplicate instance reference',
    '同じシート内で重複しない番号を割り当ててください。',
  ],
  HIER_MODULE_REFERENCE_MISSING: [
    '参照先モジュールがありません',
    'Missing module reference',
    'インスタンスの参照先を修正してください。',
  ],
  HIER_INTERFACE_VERSION_MISMATCH: [
    'インターフェースの版が不一致',
    'Interface version mismatch',
    'ポートの変更を確認し、インスタンスを最新の定義に合わせてください。',
  ],
  HIER_DANGLING_ENDPOINT: [
    '接続先の欠落',
    'Dangling endpoint',
    '参照している部品、ポート、インスタンスを確認してください。',
  ],
  HIER_BUS_SELECTION_INVALID: [
    'バスの選択範囲が無効',
    'Invalid bus selection',
    'ポートのビット幅と選択範囲を確認してください。',
  ],
  HIER_DIRECTION_CONFLICT: [
    '出力ポートの競合',
    'Conflicting drivers',
    '同一ネットを駆動するポートの方向を確認してください。',
  ],
  HIER_SIGNAL_TYPE_MISMATCH: [
    '信号種別の不一致',
    'Signal type mismatch',
    '接続するポートの信号種別を照合してください。',
  ],
  HIER_BUS_WIDTH_MISMATCH: ['バス幅の不一致', 'Bus width mismatch', 'ビット選択後の実効幅を合わせてください。'],
  HIER_RECURSIVE_INSTANCE: [
    'モジュールの循環参照',
    'Recursive instance',
    '親モジュールを子孫から参照していないか確認してください。',
  ],
  ERC_SYMBOL_MISSING: ['シンボル未登録', 'Missing symbol', 'ライブラリーから正しいシンボルを割り当ててください。'],
  ERC_COMPONENT_NOT_PLACED: ['回路図上の未配置部品', 'Unplaced component', '回路図に部品を配置してください。'],
  ERC_SYMBOL_OVERLAP: ['シンボルの重なり', 'Overlapping symbols', 'シンボルが重ならないように移動してください。'],
  ERC_DUPLICATE_WIRE: [
    '重複する配線',
    'Duplicate wire',
    '同じピン間のネットを確認し、余分な配線を整理してください。',
  ],
  ERC_WIRE_OVERLAP: ['配線の重なり', 'Overlapping wires', '重なる区間を分けて接続先を明確にしてください。'],
  ERC_WIRE_THROUGH_SYMBOL: [
    'シンボルを横切る配線',
    'Wire through symbol',
    '配線が部品本体を避けるように経路を変更してください。',
  ],
  ERC_DANGLING_WIRE_END: ['配線端の未接続', 'Dangling wire end', '配線端をピンや接続点に合わせてください。'],
  ERC_POWER_PORT_NET_MISMATCH: [
    '電源記号とネットの不一致',
    'Power port mismatch',
    '電源ネットと記号を一致させるか、配線を修正してください。',
  ],
  SCH_DRAWING_OUTSIDE_PAGE: [
    '用紙範囲外の図形',
    'Drawing outside page',
    '接続を維持して用紙内に整理し、必要なら機能別のシートに分けてください。',
  ],
  SCH_DECOUPLING_NOT_NEAR_IC: [
    'デカップリング部品とICの距離',
    'Decoupling capacitor far from IC',
    '同じ機能ブロック内の対象ICの近くに移動してください。',
  ],
};
// Diagnostic patterns use literal separators, not regular expressions.
// Parameter numbers in the localized text start at 1.
export const diagnosticPatterns: readonly (readonly [code: string, source: string, ja: string])[] = [
  [
    'HIER_EXPANSION_MODULE_REFERENCE_MISSING',
    'Module reference {} is missing',
    '参照先のモジュール $1 がありません。',
  ],
  [
    'HIER_EXPANSION_MODULE_REFERENCE_MISSING',
    'Instance {} in module {} references missing module {}',
    'モジュール $2 のインスタンス $1 が存在しないモジュール $3 を参照しています。',
  ],
  [
    'HIER_EXPANSION_RECURSIVE_INSTANCE',
    'Module instance graph recurses through {}',
    'モジュール $1 を経由して参照が循環しています。',
  ],
  [
    'HIER_EXPANSION_RECURSIVE_INSTANCE',
    'Instance {} in module {} recurses into {}',
    'モジュール $2 のインスタンス $1 から $3 への参照が循環しています。',
  ],
  ['HIER_EXPANSION_DUPLICATE_COMPONENT_PATH', 'Component path {} is not unique', '部品パス $1 が重複しています。'],
  [
    'HIER_EXPANSION_INVALID_COMPONENT_PATH',
    'Cannot create path for component {}: {}',
    '部品 $1 のパスを生成できません（$2）。',
  ],
  [
    'BOARD_SOLDERMASK_EXPANSION_INVALID',
    'Solder-mask expansion must be finite and nonnegative',
    'レジスト開口の拡張量には0以上の有限値を指定してください。',
  ],
  [
    'BOARD_SOLDERMASK_EXPANSION_INVALID',
    'Part solder-mask setting is invalid or stale: {}',
    '部品 $1 のレジスト設定が無効か、古くなっています。',
  ],
  ['BOARD_SILK_POLICY_INVALID', 'Invalid saved silkscreen policy', '保存されたシルク印刷条件が無効です。'],
  [
    'BOARD_SILK_EDGE',
    'Authored legend {} lacks {} mm board-edge clearance',
    'シルク $1 と基板端の間隔が $2 mm 未満です。',
  ],
  [
    'BOARD_SILK_MASK_CLEARANCE',
    'Authored legend {} is {} mm from a {} mask opening (minimum {} mm)',
    'シルク $1 と $3 のレジスト開口の間隔は $2 mm です（最小 $4 mm）。',
  ],
  [
    'BOARD_SILK_HOLE_CLEARANCE',
    'Authored legend {} is {} mm from a via drill (minimum 0.150 mm)',
    'シルク $1 とビア穴の間隔は $2 mm です（最小 0.150 mm）。',
  ],
  [
    'BOARD_SILK_INVALID',
    'Authored legend {} needs finite geometry, width >={} mm, and no electrical net',
    'シルク $1 には有限の座標と $2 mm 以上の線幅が必要です。ネットは割り当てられません。',
  ],
  ['BOARD_SILK_ARTWORK', '{}: Invalid artwork data', '$1 の図形データが無効です。'],
  [
    'BOARD_SILK_ARTWORK',
    '{}: Ink outside the printable area or on a mask opening',
    '$1 のインクが印刷可能領域外にあるか、レジスト開口と重なっています。',
  ],
  ['BOARD_SILK_ARTWORK', '{}: Silk spacing below minimum', '$1 のシルク間隔が最小値を下回っています。'],
  ['BOARD_SILK_ARTWORK', '{}: Silk feature below minimum width', '$1 にシルクの最小幅を下回る箇所があります。'],
  [
    'BOARD_REDUNDANT_BRANCH',
    '{}: possibly redundant short return branch ({}); retained track {} already provides the contact',
    'ネット $1 は配線 $3 で接続済みのため、短い折り返し分岐（$2）が不要な可能性があります。',
  ],
  [
    'BOARD_REDUNDANT_TRACE',
    '{}: possibly redundant contained track ({}); retained track {} already provides the contact',
    'ネット $1 は配線 $3 で接続済みのため、内側の配線（$2）が不要な可能性があります。',
  ],
  ['BOARD_KEEPOUT_VIOLATION', 'Part {} enters keep-out {}', '部品 $1 が禁止領域 $2 に入っています。'],
  [
    'BOARD_KEEPOUT_VIOLATION',
    'Track of net {} enters keep-out {}',
    'ネット $1 の配線が禁止領域 $2 に入っています。',
  ],
  [
    'BOARD_KEEPOUT_VIOLATION',
    'Via of net {} enters keep-out {}',
    'ネット $1 のビアが禁止領域 $2 に入っています。',
  ],
  [
    'BOARD_KEEPOUT_VIOLATION',
    'Pour {} (net {}) enters keep-out {}',
    'ベタ $1（ネット $2）が禁止領域 $3 に入っています。',
  ],
  [
    'BOARD_COMPONENT_HEIGHT',
    'Part {} reaches {} mm from the {} face; keep-out {} allows {} mm ({})',
    '部品 $1 の$3からの高さは $2 mm です。禁止領域 $4 の上限は $5 mm です（$6）。',
  ],
  [
    'BOARD_COMPONENT_HEIGHT',
    'Part {} reaches {} mm from the {} face; keep-out {} allows {} mm',
    '部品 $1 の$3からの高さは $2 mm です。禁止領域 $4 の上限は $5 mm です。',
  ],
  [
    'BOARD_COMPONENT_HEIGHT_UNVERIFIED',
    'Part {} is inside height limit {} ({} mm on the {}) ({}), but its height is unknown: {}',
    '部品 $1 は高さ制限領域 $2（$4で $3 mm、$5）にありますが、高さが不明です（$6）。',
  ],
  [
    'BOARD_COMPONENT_HEIGHT_UNVERIFIED',
    'Part {} is inside height limit {} ({} mm on the {}), but its height is unknown: {}',
    '部品 $1 は高さ制限領域 $2（$4で $3 mm）にありますが、高さが不明です（$5）。',
  ],
  [
    'DFM_MASK_POUR_CLEARANCE',
    '{}: {} mm; recommended >= {} mm (not a fabrication minimum)',
    '$1は $2 mm です。推奨値は $3 mm 以上です（製造下限ではありません）。',
  ],
  [
    'DFM_MASK_POUR_CLEARANCE',
    '{}: {} mm (calibrated DFM {} band; design target >= {} mm)',
    '$1は $2 mm です（DFM判定 $3、設計目標 $4 mm 以上）。',
  ],
  [
    'ERC_DUPLICATE_REFDES',
    'Reference designator {} is used by multiple components',
    'リファレンス $1 が複数の部品で重複しています。',
  ],
  ['ERC_SINGLE_PIN_NET', 'Net {} connects only one pin', 'ネット $1 に接続されているピンは1つだけです。'],
  [
    'ERC_NO_CONNECT_CONNECTED',
    'Pin {} of {} has a no-connect flag but is connected to a net',
    '$2 のピン $1 は未接続マークが付いていますが、ネットに接続されています。',
  ],
  [
    'ERC_UNKNOWN_PIN_CONNECTION',
    'Net wiring references pin {}:{} of {}, which does not exist on its current symbol',
    '$3 のピン $1:$2 は現在のシンボルに存在しません。',
  ],
  [
    'ERC_UNCONNECTED_PIN',
    'Pin {}:{} of {} is not connected to any net',
    '$3 のピン $1:$2 はどのネットにも接続されていません。',
  ],
  [
    'ERC_UNCONNECTED_COMPONENT',
    'Component {} ({}) is not connected to any net',
    '部品 $1（$2）はどのネットにも接続されていません。',
  ],
  [
    'ERC_POWER_NET_MISSING',
    'No obvious power net found (VCC/GND/VBUS)',
    '電源ネット（VCC、GND、VBUS）が見つかりません。',
  ],
  [
    'HIER_TOP_MODULE_MISSING',
    'Top module {} is not present in the schematic module definitions',
    '最上位モジュール $1 が回路図に定義されていません。',
  ],
  [
    'HIER_DUPLICATE_PORT_ID',
    'Module {} has duplicate port id {}',
    'モジュール $1 でポートID $2 が重複しています。',
  ],
  [
    'HIER_UNCONNECTED_REQUIRED_PORT',
    'Required port {} in module {} is not connected',
    'モジュール $2 の必須ポート $1 が未接続です。',
  ],
  [
    'HIER_DUPLICATE_INSTANCE_REFDES',
    'Module {} has duplicate instance reference designator {}',
    'モジュール $1 でインスタンス番号 $2 が重複しています。',
  ],
  [
    'HIER_MODULE_REFERENCE_MISSING',
    'Module instance {} in {} references missing module {}',
    '$2 のインスタンス $1 が参照するモジュール $3 は存在しません。',
  ],
  [
    'HIER_INTERFACE_VERSION_MISMATCH',
    'Instance {} in module {} expects interface version {} but {} is version {}',
    '$2 のインスタンス $1 が想定するインターフェースは第$3版ですが、$4 は第$5版です。',
  ],
  [
    'HIER_UNCONNECTED_REQUIRED_PORT',
    'Required port {} on instance {} in module {} is not connected',
    '$3 のインスタンス $2 の必須ポート $1 が未接続です。',
  ],
  [
    'HIER_DANGLING_ENDPOINT',
    'Net {} in module {} references missing component {}',
    '$2 のネット $1 が参照する部品 $3 は存在しません。',
  ],
  [
    'HIER_BUS_SELECTION_INVALID',
    'Net {} in module {} has invalid selection on port {}: {}',
    '$2 のネット $1 でポート $3 の選択範囲が無効です（$4）。',
  ],
  [
    'HIER_DANGLING_ENDPOINT',
    'Net {} in module {} references missing port {}',
    '$2 のネット $1 が参照するポート $3 は存在しません。',
  ],
  [
    'HIER_DANGLING_ENDPOINT',
    'Net {} in module {} references missing instance {}',
    '$2 のネット $1 が参照するインスタンス $3 は存在しません。',
  ],
  [
    'HIER_BUS_SELECTION_INVALID',
    'Net {} in module {} has invalid selection on instance {} port {}: {}',
    '$2 のネット $1 で $3 のポート $4 の選択範囲が無効です（$5）。',
  ],
  [
    'HIER_DANGLING_ENDPOINT',
    'Net {} in module {} references missing port {} on instance {}',
    '$2 のネット $1 が参照するポート $3 は $4 にありません。',
  ],
  [
    'HIER_DIRECTION_CONFLICT',
    'Net {} in module {} connects multiple driving ports',
    '$2 のネット $1 に複数の出力ポートが接続されています。',
  ],
  [
    'HIER_SIGNAL_TYPE_MISMATCH',
    'Net {} in module {} connects incompatible signal types',
    '$2 のネット $1 で信号の種類が一致しません。',
  ],
  [
    'HIER_BUS_WIDTH_MISMATCH',
    'Net {} in module {} connects endpoints with different effective widths',
    '$2 のネット $1 で接続先の実効ビット幅が一致しません。',
  ],
  [
    'HIER_RECURSIVE_INSTANCE',
    'Module instance graph contains a recursive reference through {}',
    '$1 を経由してモジュールが循環参照されています。',
  ],
  [
    'DRC_COMPONENT_FOOTPRINT_MISSING',
    'Component {} ({}) has no footprint',
    '部品 $1（$2）にフットプリントがありません。',
  ],
  [
    'DRC_DUPLICATE_PIN_IN_NET',
    'Pin {} appears multiple times in net {}',
    'ネット $2 にピン $1 が重複しています。',
  ],
  [
    'DRC_UNKNOWN_COMPONENT_PIN',
    'Pin {} references unknown component {}',
    'ピン $1 の参照先の部品 $2 がありません。',
  ],
  [
    'DRC_PIN_ASSIGNED_MULTIPLE_NETS',
    'Pin {} is assigned to multiple nets: {} and {}',
    'ピン $1 がネット $2 と $3 の両方に割り当てられています。',
  ],
  [
    'BOARD_OUTLINE_INVALID',
    'Native outline and legacy Edge.Cuts must not coexist',
    'ネイティブ外形と従来の Edge.Cuts は併用できません。',
  ],
  [
    'BOARD_DESIGN_RULES_LAYER_MISMATCH',
    'Board is set to {} layer(s) but design rules use the "{}" preset, which assumes {} layer(s)',
    '基板は$1層ですが、設計ルール「$2」は$3層用です。',
  ],
  [
    'BOARD_DESIGN_RULES_LAYER_MISMATCH',
    "Apply a design-rule preset matching {} layer(s), or update the board's layer_count to {}",
    '$1層用のプリセットを適用するか、基板の層数を$2に変更してください。',
  ],
  ['BOARD_DUPLICATE_PART_ID', 'Board part id {} is used more than once', '基板上の部品ID $1 が重複しています。'],
  [
    'BOARD_PART_UNKNOWN_COMPONENT',
    'Board part {} has an invalid component identity {}',
    '基板上の部品 $1 の識別子 $2 が無効です。',
  ],
  [
    'BOARD_PART_UNKNOWN_COMPONENT',
    'Board part {} references unknown component occurrence {}',
    '基板上の部品 $1 の参照先 $2 が見つかりません。',
  ],
  [
    'BOARD_DUPLICATE_COMPONENT_REALIZATION',
    'Multiple board parts realize component occurrence {}',
    '$1 に複数の基板部品が割り当てられています。',
  ],
  [
    'BOARD_PART_FOOTPRINT_MISSING',
    'Board part {} ({}) has no resolved footprint',
    '基板上の部品 $1（$2）のフットプリントを解決できません。',
  ],
  ['BOARD_PART_INVALID_LAYER', "Board part {} is on unexpected side '{}'", '部品 $1 の実装面「$2」が無効です。'],
  [
    'BOARD_COMPONENT_NOT_PLACED',
    'Component {} ({}) is not placed on the board',
    '部品 $1（$2）が基板に配置されていません。',
  ],
  [
    'BOARD_TRACE_NONPOSITIVE_WIDTH',
    'Trace {} has non-positive width {}',
    '配線 $1 の幅 $2 は正の値ではありません。',
  ],
  [
    'BOARD_VIA_DRILL_TOO_LARGE',
    'Via {} drill {} is not smaller than its diameter {}',
    'ビア $1 の穴径 $2 がランド径 $3 以上です。',
  ],
  [
    'ERC_SYMBOL_MISSING',
    '{} has no symbol in the library, so it is drawn as a placeholder with no pins',
    '$1 のシンボルがライブラリーにないため、ピンなしの仮記号で表示しています。',
  ],
  [
    'ERC_COMPONENT_NOT_PLACED',
    '{} is in the design but not placed on the sheet',
    '$1 は設計に含まれていますがシート上に配置されていません。',
  ],
  [
    'ERC_SYMBOL_OVERLAP',
    'Symbols {} and {} overlap on the sheet',
    'シンボル $1 と $2 がシート上で重なっています。',
  ],
  [
    'ERC_DUPLICATE_WIRE',
    'Net {} is wired {} times between the same two pins',
    'ネット $1 で同じピン間が$2回配線されています。',
  ],
  [
    'ERC_DUPLICATE_WIRE',
    'Nets {} are wired between the same two pins',
    'ネット $1 が同じピン間を接続しています。',
  ],
  [
    'ERC_WIRE_OVERLAP',
    'Nets {} and {} share a straight run of {} units',
    'ネット $1 と $2 の直線部分が $3 単位重なっています。',
  ],
  [
    'ERC_WIRE_THROUGH_SYMBOL',
    'Net {} runs across the {} symbol',
    'ネット $1 の配線がシンボル $2 を横切っています。',
  ],
  [
    'ERC_DANGLING_WIRE_END',
    'Net {} has a wire end that lands on nothing',
    'ネット $1 に接続先のない配線端があります。',
  ],
  [
    'SCH_DRAWING_OUTSIDE_PAGE',
    'Schematic drawing extends outside the {} ({} x {} mm) page',
    '回路図が用紙 $1（$2 × $3 mm）の範囲を超えています。',
  ],
  [
    'ERC_POWER_PORT_NET_MISMATCH',
    '{} is drawn as the {} port but is wired to {}',
    '$1 は $2 の電源記号ですが、接続先は $3 です。',
  ],
  [
    'SCH_DECOUPLING_NOT_NEAR_IC',
    '{} bypasses a rail but sits {} units from {}, the nearest IC',
    '電源のバイパス部品 $1 は最寄りのIC $3 から $2 単位離れています。',
  ],
  [
    'BOARD_ZONE_CLEARANCE',
    'Copper zones {} ({}) and {} ({}) are only {} mm apart on {}',
    '$6 のベタ $1（$2）と $3（$4）の間隔は $5 mm です。',
  ],
  [
    'BOARD_ZONE_CLEARANCE',
    'Separate different-net zone copper by at least {} mm',
    '異なるネットのベタ間隔を $1 mm 以上に広げてください。',
  ],
  [
    'BOARD_COPPER_SHORT',
    'Tracks of nets {} and {} touch/overlap on {}',
    '$3 でネット $1 と $2 の配線が接触または重複しています。',
  ],
  [
    'BOARD_DIFF_PAIR_SPACING',
    'Differential pair {} members {} / {} are only {} mm apart on {}',
    '$5 で差動ペア $1（$2 / $3）の間隔は $4 mm です。',
  ],
  [
    'BOARD_DIFF_PAIR_SPACING',
    'Increase pair edge spacing to at least {} mm',
    'ペアの配線端間隔を $1 mm 以上に広げてください。',
  ],
  [
    'BOARD_COPPER_CLEARANCE',
    'Tracks of nets {} and {} are only {} mm apart on {}',
    '$4 でネット $1 と $2 の配線間隔は $3 mm です。',
  ],
  ['BOARD_COPPER_CLEARANCE', 'Increase spacing to at least {} mm', '間隔を $1 mm 以上に広げてください。'],
  [
    'BOARD_COPPER_SHORT',
    'Track of net {} crosses pad {}.{} (net {})',
    'ネット $1 の配線がパッド $2.$3（ネット $4）を横切っています。',
  ],
  [
    'BOARD_TRACE_PAD_CLEARANCE',
    'Track of net {} is only {} mm from pad {}.{} (net {}) on {}',
    '$6 でネット $1 の配線とパッド $3.$4（ネット $5）の間隔は $2 mm です。',
  ],
  [
    'BOARD_TRACE_PAD_CLEARANCE',
    'Increase track-to-pad clearance to at least {} mm',
    '配線とパッドの間隔を $1 mm 以上に広げてください。',
  ],
  [
    'BOARD_VIA_SHORT',
    'Via of net {} touches track of net {} at ({},{})',
    '座標（$3, $4）でネット $1 のビアがネット $2 の配線に接触しています。',
  ],
  [
    'BOARD_VIA_TRACK_CLEARANCE',
    'Via of net {} is only {} mm from track of net {}',
    'ネット $1 のビアとネット $3 の配線の間隔は $2 mm です。',
  ],
  [
    'BOARD_VIA_TRACK_CLEARANCE',
    'Increase via-to-track clearance to ≥ {} mm',
    'ビアと配線の間隔を $1 mm 以上に広げてください。',
  ],
  [
    'BOARD_VIA_PAD_SHORT',
    'Via of net {} overlaps pad {}.{} (net {})',
    'ネット $1 のビアがパッド $2.$3（ネット $4）と重なっています。',
  ],
  [
    'BOARD_VIA_PAD_CLEARANCE',
    'Via of net {} is only {} mm from pad {}.{}',
    'ネット $1 のビアとパッド $3.$4 の間隔は $2 mm です。',
  ],
  [
    'BOARD_VIA_PAD_CLEARANCE',
    'Increase via-to-pad clearance to ≥ {} mm',
    'ビアとパッドの間隔を $1 mm 以上に広げてください。',
  ],
  [
    'BOARD_VIA_VIA_OVERLAP',
    'Same-net via lands {} and {} ({}) touch or overlap by {} mm',
    '同一ネット $3 のビアランド $1 と $2 が接触または $4 mm 重複しています。',
  ],
  [
    'BOARD_VIA_VIA_SHORT',
    'Vias of nets {} and {} overlap at ({},{})',
    '座標（$3, $4）でネット $1 と $2 のビアが重なっています。',
  ],
  [
    'BOARD_VIA_VIA_CLEARANCE',
    'Vias of nets {} and {} are only {} mm apart',
    'ネット $1 と $2 のビア間隔は $3 mm です。',
  ],
  [
    'BOARD_VIA_VIA_CLEARANCE',
    'Increase via-to-via clearance to ≥ {} mm',
    'ビア間隔を $1 mm 以上に広げてください。',
  ],
  ['BOARD_PART_OVERLAP', 'Footprints {} and {} overlap', 'フットプリント $1 と $2 が重なっています。'],
  [
    'BOARD_PAD_OUTSIDE_OUTLINE',
    'Pad {}.{} is outside or too close to the board edge ({} mm)',
    'パッド $1.$2 が基板外にあるか、基板端に近すぎます（$3 mm）。',
  ],
  [
    'BOARD_PAD_EDGE_CLEARANCE',
    'Pad {}.{} is outside or too close to the board edge ({} mm)',
    'パッド $1.$2 が基板外にあるか、基板端に近すぎます（$3 mm）。',
  ],
  [
    'BOARD_VIA_OUTSIDE_OUTLINE',
    'Via {} is outside or too close to the board edge ({} mm)',
    'ビア $1 が基板外にあるか、基板端に近すぎます（$2 mm）。',
  ],
  [
    'BOARD_VIA_EDGE_CLEARANCE',
    'Via {} is outside or too close to the board edge ({} mm)',
    'ビア $1 が基板外にあるか、基板端に近すぎます（$2 mm）。',
  ],
  [
    'BOARD_COPPER_OUTSIDE_OUTLINE',
    'Track of net {} extends outside the board outline',
    'ネット $1 の配線が基板外形を超えています。',
  ],
  [
    'BOARD_EDGE_CLEARANCE',
    'Track of net {} is only {} mm from the board edge',
    'ネット $1 の配線と基板端の距離は $2 mm です。',
  ],
  [
    'BOARD_EDGE_CLEARANCE',
    'Keep copper ≥ {} mm from the board edge',
    '銅箔を基板端から $1 mm 以上離してください。',
  ],
  [
    'DFM_TRACE_SPACING',
    '{}: {} mm; required >= {} mm (saved manufacturing rule)',
    '$1 は $2 mm です。保存済みの製造ルールでは $3 mm 以上が必要です。',
  ],
  [
    'DFM_TRACE_PAD_SPACING',
    '{}: {} mm; required >= {} mm (saved manufacturing rule)',
    '$1 は $2 mm です。保存済みの製造ルールでは $3 mm 以上が必要です。',
  ],
  [
    'DFM_PAD_SPACING',
    '{}: {} mm; required >= {} mm (saved manufacturing rule)',
    '$1 は $2 mm です。保存済みの製造ルールでは $3 mm 以上が必要です。',
  ],
  [
    'DFM_OVERLAPPING_TRACE',
    'Traces {} and {} overlap collinearly for {} mm on {}',
    '$4 の配線 $1 と $2 が同一直線上で $3 mm 重複しています。',
  ],
  ['DFM_ACUTE_CORNER', 'Acute copper junction: {} degrees', '銅箔の接合部が鋭角です（$1°）。'],
  [
    'DFM_POUR_ONLY_STUB',
    'Trace {} end on {} touches no same-net pad, via or trace; only the pour covers it',
    '$2 の配線 $1 の端はベタだけに接し、同一ネットのパッド・ビア・配線に接していません。',
  ],
  [
    'DFM_SHORT_SEGMENT',
    'Trace {} on {} is {} mm long; house rule requires >= 0.3 mm',
    '$2 の配線 $1 は長さ $3 mm です。設計基準は 0.3 mm 以上です。',
  ],
  [
    'DFM_NON_45_SEGMENT',
    'Trace {} on {} is {} degrees off the nearest 45-degree direction',
    '$2 の配線 $1 は最寄りの45°刻みの方向から $3° ずれています。',
  ],
  [
    'DFM_VIA_ANNULAR_RING',
    'Via annular width {} mm; profile target >= 0.075 mm',
    'ビアの環状幅は $1 mm です。プロファイルの目標は 0.075 mm 以上です。',
  ],
  [
    'DFM_VIA_ANNULAR_RING',
    'Via annular width {} mm; JLCPCB minimum >= 0.05 mm',
    'ビアの環状幅は $1 mm です。JLCPCBの最小値は 0.05 mm です。',
  ],
  [
    'DFM_PTH_ANNULAR_RING',
    'Component PTH annular width {} mm; profile target >= {} mm',
    '部品のめっき穴の環状幅は $1 mm です。プロファイルの目標は $2 mm 以上です。',
  ],
  [
    'DFM_PTH_ANNULAR_RING',
    'Component PTH annular width {} mm; JLCPCB minimum >= {} mm',
    '部品のめっき穴の環状幅は $1 mm です。JLCPCBの最小値は $2 mm です。',
  ],
  ['DFM_SINGLE_LAYER_VIA', 'Via {} connects {} layer(s): {}', 'ビア $1 の接続層数は $2 です（$3）。'],
  [
    'DFM_POUR_NECK_UNCHECKED',
    'Copper neck check unavailable on {} {}: {}',
    '$1 $2 の銅箔のくびれを検査できません（$3）。',
  ],
  [
    'DFM_POUR_NECK',
    '{} {}: copper joining physical pad/via anchors separates below the {} mm minimum-width probe ({} surviving groups)',
    '$1 $2 でパッド・ビア間の銅箔が最小幅 $3 mm の検査で $4 群に分離します。',
  ],
  [
    'DFM_ORPHAN_COPPER',
    '{}: copper island reaches no same-net component pad ({} traces, {} vias)',
    'ネット $1 の孤立銅箔は同一ネットの部品パッドに接続していません（配線$2本、ビア$3個）。',
  ],
  [
    'DFM_VIA_TO_PAD',
    '{}: {} mm (calibrated DFM {} band; design target >= {} mm)',
    '$1 は $2 mm です（DFM判定 $3、設計目標 $4 mm 以上）。',
  ],
  [
    'DFM_THT_TO_SMD',
    '{}: {} mm (calibrated DFM {} band; design target >= {} mm)',
    '$1 は $2 mm です（DFM判定 $3、設計目標 $4 mm 以上）。',
  ],
  [
    'DFM_SILK_WIDTH',
    '{}: {} mm (calibrated DFM {} band; design target >= {} mm)',
    '$1 は $2 mm です（DFM判定 $3、設計目標 $4 mm 以上）。',
  ],
  [
    'DFM_SILK_PAD',
    '{}: {} mm (calibrated DFM {} band; design target >= {} mm)',
    '$1 は $2 mm です（DFM判定 $3、設計目標 $4 mm 以上）。',
  ],
  [
    'DFM_SILK_HOLE',
    '{}: {} mm (calibrated DFM {} band; design target >= {} mm)',
    '$1 は $2 mm です（DFM判定 $3、設計目標 $4 mm 以上）。',
  ],
  [
    'DFM_VIA_TO_PAD',
    '{}: {} mm; recommended >= {} mm (not a fabrication minimum)',
    '$1 は $2 mm です。推奨値は $3 mm 以上です（製造下限ではありません）。',
  ],
  [
    'DFM_THT_TO_SMD',
    '{}: {} mm; recommended >= {} mm (not a fabrication minimum)',
    '$1 は $2 mm です。推奨値は $3 mm 以上です（製造下限ではありません）。',
  ],
  [
    'DFM_SILK_WIDTH',
    '{}: {} mm; recommended >= {} mm (not a fabrication minimum)',
    '$1 は $2 mm です。推奨値は $3 mm 以上です（製造下限ではありません）。',
  ],
  [
    'DFM_SILK_PAD',
    '{}: {} mm; recommended >= {} mm (not a fabrication minimum)',
    '$1 は $2 mm です。推奨値は $3 mm 以上です（製造下限ではありません）。',
  ],
  [
    'DFM_SILK_HOLE',
    '{}: {} mm; recommended >= {} mm (not a fabrication minimum)',
    '$1 は $2 mm です。推奨値は $3 mm 以上です（製造下限ではありません）。',
  ],
  [
    'DFM_VIA_IN_PAD_TOLERANCE',
    '{} on {}.{} has {} mm drill containment margin, below the {} mm radial budget',
    '$2.$3 の $1 の穴端の余裕は $4 mm で、半径方向の公差 $5 mm を下回ります。',
  ],
  ['DFM_VIA_IN_PAD_PROCESS', 'Required process: {}', '必要な工程は $1 です。'],
  [
    'DFM_VIA_IN_PAD_PROCESS',
    'Via-in-pad geometry or filling is incompatible ({})',
    'パッド内ビアの形状または充填条件が不適合です（$1）。',
  ],
  [
    'MFG_VIA_SPAN_INVALID',
    '{} vias span layers outside the {}-layer stackup ({})',
    '$2層の積層範囲外にまたがるビアが$1個あります（$3）。',
  ],
  [
    'MFG_HDI_VIA_PROCESS',
    '{} blind/buried/micro vias are drilled per layer pair: {}',
    'ブラインド・ベリード・マイクロビア計$1個を層ペアごとに加工します（$2）。',
  ],
  ['MFG_IMPORT_INCOMPLETE', '{} ({} items): {}', '$1（$2件）$3'],
  [
    'MFG_HDI_STACKUP_REQUIRED',
    'Specify HDI build-up requirements with ENIG or provide a valid ENIG stackup',
    'ENIG仕上げとHDI積層条件を指定するか、有効なENIG積層表を登録してください。',
  ],
  [
    'MFG_STACKUP_INVALID',
    'The board stackup cannot be built as declared: {}',
    '指定の基板積層を構成できません（$1）。',
  ],
  [
    'DFM_CHECKS_DISABLED',
    'Manufacturing/assembly DFM checks are disabled; fabrication export is blocked',
    '製造・実装のDFM検査が無効のため製造出力できません。',
  ],
  [
    'BOARD_DIFF_PAIR_NET_MISSING',
    'Differential pair {} references missing net(s) {} / {}',
    '差動ペア $1 の参照先ネット（$2 / $3）に欠落があります。',
  ],
  [
    'BOARD_DIFF_PAIR_SKEW',
    'Differential pair {} skew is {} mm (limit {} mm)',
    '差動ペア $1 の長さ差は $2 mm です（上限 $3 mm）。',
  ],
  [
    'MFG_VIA_HOLE_CLEARANCE',
    'Drilled holes {} and {} have {} mm edge spacing (minimum {} mm)',
    '穴 $1 と $2 の端間隔は $3 mm です（下限 $4 mm）。',
  ],
  [
    'BOARD_TRACK_TOO_THIN',
    'Track on net {} is {} mm wide, below the {} mm minimum',
    'ネット $1 の配線幅は $2 mm で、最小幅 $3 mm を下回ります。',
  ],
  [
    'BOARD_TRACK_TOO_THIN',
    'Track is {} mm wide, below the {} mm minimum',
    '配線幅は $1 mm で、最小幅 $2 mm を下回ります。',
  ],
  [
    'BOARD_NET_UNROUTED',
    'Net {} is not fully routed ({}/{} connections)',
    'ネット $1 は未配線です（$2/$3 接続済み）。',
  ],
  [
    'BOARD_HOLE_CLEARANCE',
    'Drilled hole of {} {} is only {} mm from {} copper of net {} (minimum {} mm)',
    '$1 $2 の穴とネット $5 の銅箔（$4）の距離は $3 mm です（下限 $6 mm）。',
  ],
  [
    'BOARD_PTH_ANNULAR_WIDTH',
    'Plated hole {}.{} has a {} mm annular width (minimum {} mm)',
    'めっき穴 $1.$2 の環状幅は $3 mm です（下限 $4 mm）。',
  ],
  [
    'BOARD_PLACEMENT_GROUP_SPREAD',
    'Placement group {} ({}) spans {} mm between {} and {}; limit {} mm',
    '配置グループ $1（$2）で $4 と $5 の距離は $3 mm です（上限 $6 mm）。',
  ],
  [
    'BOARD_VIA_SIZE_RULE',
    "Via {} {} is {} mm, {} the {} mm limit of rule '{}'",
    'ビア $1 の $2 は $3 mm です。ルール「$6」の制限 $5 mm に対して$4です。',
  ],
  [
    'DFM_DANGLING_TRACE',
    'Trace end has no same-net copper destination',
    '配線端が同一ネットの銅箔に接続されていません。',
  ],
  [
    'DFM_VIA_IN_PAD_PROCESS',
    'Via hole is fully inside an SMD land; filled/capped process requires verification',
    'ビア穴は表面実装ランド内に収まっています。充填・キャップ工程を確認してください。',
  ],
  [
    'DFM_VIA_IN_PAD_PROCESS',
    'Via hole partially overlaps an SMD land; filled/capped process requires verification',
    'ビア穴が表面実装ランドと部分的に重なっています。充填・キャップ工程を確認してください。',
  ],
  [
    'DFM_VIA_IN_PAD_PROCESS',
    'Via-in-pad geometry matches the specified process',
    'パッド内ビアの形状は指定された工程に適合しています。',
  ],
  [
    'DFM_VIA_IN_PAD_PROCESS',
    'Specify the matching via-in-pad process in design rules',
    '設計ルールで形状に合うパッド内ビア工程を指定してください。',
  ],
  [
    'DFM_VIA_IN_PAD_PROCESS',
    'Check drill containment, tolerance, pad net, filling and capping.',
    '穴の内包、公差、パッドのネット、充填とキャップを確認してください。',
  ],
  [
    'MFG_IMPORTED_ZONE_FILL_STALE',
    'Physical copper, pads, zone settings, keepouts, net mapping or design rules changed after the native zone fill was imported',
    'ベタの取り込み後に銅箔、パッド、ゾーン設定、禁止領域、ネット割り当て、設計ルールのいずれかが変更されています。',
  ],
  [
    'MFG_IMPORTED_ZONE_FILL_INVALID',
    'Imported native zone geometry or its source binding is invalid',
    '取り込んだベタの形状または元データとの対応が無効です。',
  ],
  [
    'MFG_IMPORTED_ZONE_UNFILLED',
    'Source contains a zone without a saved fill',
    '元の基板に塗りつぶしが保存されていないゾーンがあります。',
  ],
  [
    'PCBA_NO_SOURCING_PLAN',
    'No JLCPCB sourcing plan saved; checking {} placed non-mechanical part(s) with footprint defaults',
    'JLCPCBの部品選定が未保存のため、配置済みの機構部品以外の$1点をフットプリントの既定値で検査します。',
  ],
  [
    'PCBA_UNPLACED_PART',
    'Assembled part {} ({}) is not placed on the PCB',
    '実装部品 $1（$2）が基板に配置されていません。',
  ],
  [
    'PCBA_POLARIZED_ORIENTATION_UNVERIFIED',
    'Polarized part {} ({}, {}) rotation offset ({}°) is {} and not verified against EasyEDA/JLCPCB',
    '極性部品 $1（$2、$3）の回転補正 $4° は$5で、EasyEDA/JLCPCBとの照合が済んでいません。',
  ],
  [
    'PCBA_REFDES_COLLISION',
    'Assembly designators cannot be uniquely flattened: {}',
    '実装用リファレンスを一意に展開できません（$1）。',
  ],
  [
    'PCBA_BOM_CPL_MISMATCH',
    'JLCPCB BOM contains zero assembled rows while PCB has assembled parts',
    '基板に実装部品がありますが、JLCPCBのBOMに実装行がありません。',
  ],
  [
    'PCBA_SMD_EDGE_CLEARANCE',
    'SMD pad {}.{} is {} mm from board edge (PCBA target >= {} mm)',
    '表面実装パッド $1.$2 と基板端の距離は $3 mm です（実装目標 $4 mm 以上）。',
  ],
  [
    'PCBA_SOLDER_MASK_BRIDGE',
    'Solder mask web between {}.{} and {}.{} is {} mm (< {} mm minimum; bridge risk)',
    '$1.$2 と $3.$4 の間のレジスト幅は $5 mm で、下限 $6 mm 未満です。はんだブリッジのおそれがあります。',
  ],
  [
    'PCBA_MOUNTING_HOLE_INTERFERENCE',
    'Part {} is {} mm from mounting hole {} center (est. screw head radius {} mm, keepout {} mm)',
    '部品 $1 は取付穴 $3 の中心から $2 mm です（推定ねじ頭半径 $4 mm、禁止範囲 $5 mm）。',
  ],
  [
    'PCBA_TOMBSTONE_THERMAL_IMBALANCE',
    '2-pin SMD part {} has asymmetric thermal mass between pads (solid pour: {}/{}, max trace: {}/{} mm; tombstone risk)',
    '2端子部品 $1 の両パッドの熱容量が非対称です（ベタ直結 $2 / $3、最大配線幅 $4 / $5 mm）。部品立ちのおそれがあります。',
  ],
  [
    'PCBA_DOUBLE_SIDED_ASSEMBLY',
    'SMD parts are placed on both faces ({} front, {} back); requires Standard PCBA instead of single-sided Economic',
    '表面実装部品が両面にあります（表$1点、裏$2点）。片面用のEconomicではなくStandard PCBAが必要です。',
  ],
  [
    'PCBA_EXTENDED_PARTS_COUNT',
    'BOM uses {} unique Extended-tier JLCPCB parts (exceeds {} advisory threshold)',
    'BOMのJLCPCB Extended部品は$1種類で、推奨上限の$2種類を超えています。',
  ],
  [
    'PCBA_TALL_PART_SHADOW',
    'Low-profile part {} (h={} mm) is {} mm from tall part {} (h={} mm; nozzle/shadow target >= {} mm)',
    '低背部品 $1（高さ $2 mm）と高背部品 $4（高さ $5 mm）の距離は $3 mm です（ノズル干渉回避の目標 $6 mm 以上）。',
  ],
  [
    'PCBA_FINE_PITCH_FIDUCIAL',
    '{} face has fine-pitch IC(s) (<= 0.55 mm pitch) with {} fiducial marker(s); >= 2 diagonal fiducials recommended',
    '$1に0.55 mmピッチ以下のICがあり、位置合わせマークは$2個です。対角に2個以上の配置を推奨します。',
  ],
  [
    'PCBA_FIDUCIAL_SPAN',
    '{} fiducials are separated by only {} mm (< 25% of {} mm board diagonal); place fiducials near opposite corners',
    '$1の位置合わせマークの間隔は $2 mm で、基板対角長 $3 mm の25%未満です。対角の隅に近づけてください。',
  ],
  [
    'PCBA_FIDUCIAL_KEEPOUT',
    'Pad {}.{} is {} mm from fiducial {} center (keepout >= {} mm)',
    'パッド $1.$2 と位置合わせマーク $4 の中心の距離は $3 mm です（禁止範囲 $5 mm 以上）。',
  ],
  [
    'PCBA_THERMAL_PAD_PASTE',
    'Large exposed pad {}.{} ({}x{} mm) segmented into {} stencil windowpanes ({}% paste coverage)',
    '大型露出パッド $1.$2（$3 × $4 mm）のステンシル開口を$5分割しました（ペースト被覆率 $6%）。',
  ],
  [
    'PCBA_STENCIL_AREA_RATIO',
    'Paste aperture for {}.{} has IPC-7525 area ratio {} (< {} at {} mm stencil; insufficient solder release risk)',
    '$1.$2 の開口面積比は $3 です。厚さ $5 mm のステンシルでIPC-7525の下限 $4 を下回り、はんだの抜けが悪くなるおそれがあります。',
  ],
  [
    'PCBA_STENCIL_BRIDGE',
    'Stencil metal web between {}.{} and {}.{} is {} mm (< {} mm minimum; stencil tearing/bridge risk)',
    '$1.$2 と $3.$4 の間のステンシル幅は $5 mm で、下限 $6 mm 未満です。破れやはんだブリッジのおそれがあります。',
  ],
];
