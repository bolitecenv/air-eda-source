/// What the symbol and footprint editors say and offer, kept apart from how
/// they behave. Tool set, keys and placement defaults follow KiCad's symbol
/// and footprint editors.

import { type TextLookup } from '../common/catalog';
export type LibraryKind = 'symbols' | 'footprints';

export type Tool = 'select' | 'move' | 'pin' | 'pad' | 'line' | 'rect' | 'circle' | 'polygon' | 'delete';

export type ToolSpec = { id: Tool; label: string; key: string; hint: string; group: 'edit' | 'place' | 'draw' };

export function libraryEditorConfig(kind: LibraryKind, t: TextLookup) {
  const COPY: Record<LibraryKind, { title: string; noun: string; idPlaceholder: string; idHint: string; drawingLabel: string }> = {
    symbols: { title: t('ui.symbol'), noun: t('ui.symbol'), idPlaceholder: 'my_part', idHint: t('ui.letters_digits_underscores_and_hyphens'), drawingLabel: t('ui.graphics') },
    footprints: { title: t('ui.footprint'), noun: t('ui.footprint'), idPlaceholder: 'MyLib:MyFootprint', idHint: t('ui.library_name_item_name'), drawingLabel: t('ui.silkscreen') },
  };

  const DRAW_TOOLS: ToolSpec[] = [
    { id: 'line', label: t('ui.line'), key: 'L', hint: t('ui.click_to_add_points_double_click_enter'), group: 'draw' },
    { id: 'rect', label: t('ui.rectangle'), key: 'B', hint: t('ui.click_opposite_corners_or_drag_to_draw'), group: 'draw' },
    { id: 'circle', label: t('ui.circle'), key: 'C', hint: t('ui.click_the_center_then_click_the_radius'), group: 'draw' },
    { id: 'polygon', label: t('ui.polygon'), key: 'G', hint: t('ui.click_to_add_vertices_double_click_or'), group: 'draw' },
  ];

  const TOOLS: Record<LibraryKind, ToolSpec[]> = {
    symbols: [
      { id: 'select', label: t('ui.select'), key: 'V', hint: t('ui.click_to_select_r_rotates_and_delete'), group: 'edit' },
      { id: 'move', label: t('ui.move'), key: 'M', hint: t('ui.drag_an_item_to_move_it'), group: 'edit' },
      { id: 'pin', label: t('ui.pin'), key: 'P', hint: t('ui.click_to_place_a_pin_r_rotates'), group: 'place' },
      ...DRAW_TOOLS,
      { id: 'delete', label: t('ui.delete'), key: 'D', hint: t('ui.click_an_item_to_delete_it'), group: 'edit' },
    ],
    footprints: [
      { id: 'select', label: t('ui.select'), key: 'V', hint: t('ui.click_to_select_r_rotates_and_delete'), group: 'edit' },
      { id: 'move', label: t('ui.move'), key: 'M', hint: t('ui.drag_an_item_to_move_it'), group: 'edit' },
      { id: 'pad', label: t('ui.pad'), key: 'P', hint: t('ui.click_to_place_a_pad_or_drag'), group: 'place' },
      ...DRAW_TOOLS,
      { id: 'delete', label: t('ui.delete'), key: 'D', hint: t('ui.click_an_item_to_delete_it'), group: 'edit' },
    ],
  };
  return { copy: COPY[kind], tools: TOOLS[kind] };
}

/// KiCad's electrical pin types.
export const PIN_TYPES = [
  ['input', 'library.pinType.input'],
  ['output', 'library.pinType.output'],
  ['bidirectional', 'library.pinType.bidirectional'],
  ['tri_state', 'library.pinType.tri_state'],
  ['passive', 'library.pinType.passive'],
  ['free', 'library.pinType.free'],
  ['unspecified', 'library.pinType.unspecified'],
  ['power_in', 'library.pinType.power_in'],
  ['power_out', 'library.pinType.power_out'],
  ['open_collector', 'library.pinType.open_collector'],
  ['open_emitter', 'library.pinType.open_emitter'],
  ['no_connect', 'library.pinType.no_connect'],
] as const;

/// Pin orientation as KiCad names it: the way the pin points from its
/// connection end toward the body. Angles are in the editor's y-down space.
export const PIN_ORIENTATIONS = [
  ['0', 'library.orientation.0'],
  ['90', 'library.orientation.90'],
  ['180', 'library.orientation.180'],
  ['270', 'library.orientation.270'],
] as const;

export const PAD_SHAPES = [
  ['rect', 'library.padShape.rect'],
  ['roundrect', 'library.padShape.roundrect'],
  ['circle', 'library.padShape.circle'],
  ['oval', 'library.padShape.oval'],
] as const;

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

export const ITEM_NOUN = new Map([
  ['pin', 'library.item.pin'],
  ['pad', 'library.item.pad'],
  ['rect', 'library.item.rect'],
  ['circle', 'library.item.circle'],
  ['line', 'library.item.line'],
  ['polyline', 'library.item.polyline'],
  ['arc', 'library.item.arc'],
  ['text', 'library.item.text'],
]);

export const FIELD_LABEL = new Map([
  ['number', 'library.field.number'],
  ['name', 'library.field.name'],
  ['type', 'library.field.type'],
  ['shape', 'library.field.shape'],
  ['text', 'library.field.text'],
  ['x', 'library.field.x'],
  ['y', 'library.field.y'],
  ['width', 'library.field.width'],
  ['height', 'library.field.height'],
  ['radius', 'library.field.radius'],
  ['length', 'library.field.length'],
  ['angle', 'library.field.angle'],
  ['side', 'library.field.side'],
]);
export const FIELD_ORDER = ['number', 'name', 'type', 'shape', 'text', 'x', 'y', 'width', 'height', 'radius', 'length', 'angle', 'side'];
export const LENGTH_FIELDS = new Set(['x', 'y', 'width', 'height', 'radius', 'length']);

export const ISSUE_TEXT = new Map([
  ['NO_PINS', 'library.issue.NO_PINS'],
  ['NO_PADS', 'library.issue.NO_PADS'],
  ['MISSING_NUMBER', 'library.issue.MISSING_NUMBER'],
  ['DUPLICATE_ITEM_ID', 'library.issue.DUPLICATE_ITEM_ID'],
  ['INVALID_SIZE', 'library.issue.INVALID_SIZE'],
  ['INVALID_RADIUS', 'library.issue.INVALID_RADIUS'],
  ['INVALID_COORDINATE', 'library.issue.INVALID_COORDINATE'],
  ['INVALID_POINTS', 'library.issue.INVALID_POINTS'],
  ['MISSING_NAME', 'library.issue.MISSING_NAME'],
]);

/// The library's own refusals, said the way the editor's user needs them.
export const SERVER_MESSAGE = new Map<string, keyof typeof import('../locales/en.json')>([
  ['footprint has no pads', 'library.server.lastPad'],
  ['symbol has no pins', 'library.server.lastPin'],
  ['library item already exists', 'library.server.duplicateId'],
  ['invalid library id', 'library.server.invalidId'],
  ['invalid footprint ref', 'library.server.invalidRef'],
]);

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
