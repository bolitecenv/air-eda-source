/// What the symbol and footprint editors say and offer, kept apart from how
/// they behave. Tool set, keys and placement defaults follow KiCad's symbol
/// and footprint editors.

export type LibraryKind = 'symbols' | 'footprints';

export type Tool = 'select' | 'move' | 'pin' | 'pad' | 'line' | 'rect' | 'circle' | 'polygon' | 'delete';

export type ToolSpec = { id: Tool; label: string; key: string; hint: string; group: 'edit' | 'place' | 'draw' };

export function libraryEditorConfig(kind: LibraryKind, t: (ja: string, en: string) => string) {
  const COPY: Record<LibraryKind, { title: string; noun: string; idPlaceholder: string; idHint: string; drawingLabel: string }> = {
    symbols: { title: t('シンボル', 'symbol'), noun: t('シンボル', 'symbol'), idPlaceholder: 'my_part', idHint: t('英数字・_・- のみ', 'Letters, digits, underscores and hyphens'), drawingLabel: t('図形', 'Graphics') },
    footprints: { title: t('フットプリント', 'footprint'), noun: t('フットプリント', 'footprint'), idPlaceholder: 'MyLib:MyFootprint', idHint: t('ライブラリ名:名前', 'Library name:item name'), drawingLabel: t('シルク', 'Silkscreen') },
  };

  const DRAW_TOOLS: ToolSpec[] = [
    { id: 'line', label: t('線', 'Line'), key: 'L', hint: t('クリックで点を足す。ダブルクリック・Enter・右クリックで終了、Esc で取り消し', 'Click to add points. Double-click, Enter or right-click to finish. Esc cancels.'), group: 'draw' },
    { id: 'rect', label: t('矩形', 'Rectangle'), key: 'B', hint: t('クリックで角を決め、もう一度クリックで対角を確定（ドラッグでも可）。Esc で取り消し', 'Click opposite corners or drag to draw. Esc cancels.'), group: 'draw' },
    { id: 'circle', label: t('円', 'Circle'), key: 'C', hint: t('クリックで中心を決め、もう一度クリックで半径を確定（ドラッグでも可）。Esc で取り消し', 'Click the center, then click the radius or drag. Esc cancels.'), group: 'draw' },
    { id: 'polygon', label: t('多角形', 'Polygon'), key: 'G', hint: t('クリックで頂点を足す。ダブルクリック・Enter で閉じて終了、Esc で取り消し', 'Click to add vertices. Double-click or press Enter to close. Esc cancels.'), group: 'draw' },
  ];

  const TOOLS: Record<LibraryKind, ToolSpec[]> = {
    symbols: [
      { id: 'select', label: t('選択', 'Select'), key: 'V', hint: t('クリックで選択。R で回転、Delete で削除', 'Click to select. R rotates and Delete removes the selection.'), group: 'edit' },
      { id: 'move', label: t('移動', 'Move'), key: 'M', hint: t('項目をドラッグして動かす', 'Drag an item to move it.'), group: 'edit' },
      { id: 'pin', label: t('ピン', 'Pin'), key: 'P', hint: t('クリックでピンを置く。R で向きを変える、Insert で次のピンを 2.54 mm 先に', 'Click to place a pin. R rotates it. Insert adds the next pin 2.54 mm away.'), group: 'place' },
      ...DRAW_TOOLS,
      { id: 'delete', label: t('削除', 'Delete'), key: 'D', hint: t('クリックした項目を削除', 'Click an item to delete it.'), group: 'edit' },
    ],
    footprints: [
      { id: 'select', label: t('選択', 'Select'), key: 'V', hint: t('クリックで選択。R で回転、Delete で削除', 'Click to select. R rotates and Delete removes the selection.'), group: 'edit' },
      { id: 'move', label: t('移動', 'Move'), key: 'M', hint: t('項目をドラッグして動かす', 'Drag an item to move it.'), group: 'edit' },
      { id: 'pad', label: t('パッド', 'Pad'), key: 'P', hint: t('クリックでパッドを置く（ドラッグで寸法指定）。Insert で次のパッドを同じ間隔で', 'Click to place a pad or drag to size it. Insert repeats the pad spacing.'), group: 'place' },
      ...DRAW_TOOLS,
      { id: 'delete', label: t('削除', 'Delete'), key: 'D', hint: t('クリックした項目を削除', 'Click an item to delete it.'), group: 'edit' },
    ],
  };
  return { copy: COPY[kind], tools: TOOLS[kind] };
}

/// KiCad's electrical pin types.
export const PIN_TYPES = [
  ['input', '入力'],
  ['output', '出力'],
  ['bidirectional', '双方向'],
  ['tri_state', 'トライステート'],
  ['passive', 'パッシブ'],
  ['free', 'フリー'],
  ['unspecified', '未指定'],
  ['power_in', '電源入力'],
  ['power_out', '電源出力'],
  ['open_collector', 'オープンコレクタ'],
  ['open_emitter', 'オープンエミッタ'],
  ['no_connect', '未接続'],
] as const;

/// Pin orientation as KiCad names it: the way the pin points from its
/// connection end toward the body. Angles are in the editor's y-down space.
export const PIN_ORIENTATIONS = [
  ['0', '右'],
  ['90', '下'],
  ['180', '左'],
  ['270', '上'],
] as const;

export const PAD_SHAPES = [['rect', '角'], ['roundrect', '角丸'], ['circle', '円'], ['oval', '長円']] as const;

export type PinTemplate = { angle: number; length: number; type: string; name: string };
export type PadTemplate = { mount: 'smd' | 'tht'; shape: string; width: number; height: number; drill: number };
export type SilkTemplate = { width: number; side: 'front' | 'back' };

/// KiCad defaults: a 100 mil (2.54 mm) passive pin; a 1 mm round-rect SMD pad
/// or a 1.7 mm round THT pad with a 1.0 mm drill; 0.12 mm silk on the front.
export const DEFAULT_PIN: PinTemplate = { angle: 0, length: 2.54, type: 'passive', name: '' };
export const DEFAULT_PAD: Record<PadTemplate['mount'], PadTemplate> = {
  smd: { mount: 'smd', shape: 'roundrect', width: 1.0, height: 1.0, drill: 0 },
  tht: { mount: 'tht', shape: 'circle', width: 1.7, height: 1.7, drill: 1.0 },
};
export const DEFAULT_SILK: SilkTemplate = { width: 0.12, side: 'front' };

export const ITEM_NOUN: Record<string, string> = {
  pin: 'ピン', pad: 'パッド', rect: '矩形', circle: '円', line: '線', polyline: '線', arc: '円弧', text: '文字',
};

export const FIELD_LABEL: Record<string, string> = {
  number: '番号', name: '名前', type: '電気的種類', shape: '形状', text: '文字',
  x: 'X', y: 'Y', width: '幅', height: '高さ', radius: '半径', length: '長さ', angle: '向き', side: '面',
};
export const FIELD_ORDER = ['number', 'name', 'type', 'shape', 'text', 'x', 'y', 'width', 'height', 'radius', 'length', 'angle', 'side'];
export const LENGTH_FIELDS = new Set(['x', 'y', 'width', 'height', 'radius', 'length']);

export const ISSUE_TEXT: Record<string, string> = {
  NO_PINS: 'ピンがありません。シンボルには最低 1 本必要です。',
  NO_PADS: 'パッドがありません。フットプリントには最低 1 つ必要です。',
  MISSING_NUMBER: '番号が空のピンがあります。',
  DUPLICATE_ITEM_ID: '項目 ID が重複しています。',
  INVALID_SIZE: '幅と高さは正の値にしてください。',
  INVALID_RADIUS: '半径は正の値にしてください。',
  INVALID_COORDINATE: '座標が数値ではありません。',
  INVALID_POINTS: '線には 2 点以上が必要です。',
  MISSING_NAME: '名前が空です。',
};

/// The library's own refusals, said the way the editor's user needs them.
export const SERVER_MESSAGE: Record<string, string> = {
  'footprint has no pads': '最後のパッドは削除できません（フットプリントには最低 1 つ必要です）',
  'symbol has no pins': '最後のピンは削除できません（シンボルには最低 1 本必要です）',
  'library item already exists': '同じ ID がすでにあります',
  'invalid library id': 'ID の形式が正しくありません',
  'invalid footprint ref': 'ID は「ライブラリ名:名前」の形にしてください',
};

/// Footprints are stored in canvas units (10 per mm). The editor shows and
/// accepts millimetres; symbols are already in millimetres.
export function unitScale(kind: LibraryKind): number {
  return kind === 'footprints' ? 10 : 1;
}

export function trimNumber(value: number): string {
  return String(Math.round(value * 1000) / 1000);
}

/// "A3" → "A4", "12" → "13", "VCC" → "VCC": KiCad's increment on repeat.
export function incrementLabel(label: string): string {
  const match = /^(.*?)(\d+)$/.exec(label);
  if (!match) return label;
  const next = String(Number(match[2]) + 1).padStart(match[2].length, '0');
  return `${match[1]}${next}`;
}

/// Grid pitches in each library's own units, KiCad's sets. Symbols are in mm
/// and default to 100 mil so pins land on the schematic's grid; footprints are
/// in canvas units (10 per mm) and default to 0.1 mm.
export const GRID_PRESETS: Record<LibraryKind, Array<{ value: number; label: string }>> = {
  symbols: [
    { value: 2.54, label: '2.54 mm (100 mil)' },
    { value: 1.27, label: '1.27 mm (50 mil)' },
    { value: 0.635, label: '0.635 mm (25 mil)' },
    { value: 0.254, label: '0.254 mm (10 mil)' },
  ],
  footprints: [
    { value: 25.4, label: '2.54 mm (100 mil)' },
    { value: 12.7, label: '1.27 mm (50 mil)' },
    { value: 10, label: '1.0 mm' },
    { value: 5, label: '0.5 mm' },
    { value: 2.5, label: '0.25 mm' },
    { value: 1, label: '0.1 mm' },
    { value: 0.5, label: '0.05 mm' },
  ],
};

export type GridState = { visible: boolean; pitch: number; snap: boolean };

export const DEFAULT_GRID: Record<LibraryKind, GridState> = {
  symbols: { visible: true, pitch: 2.54, snap: true },
  footprints: { visible: true, pitch: 1, snap: true },
};
