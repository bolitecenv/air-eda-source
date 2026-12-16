import { useLabel } from '../common/labels';
import { useText } from '../common/language';
import type { SchematicAnnotationDto } from './types';
import type { ToolMode } from './schematicInteractionHelpers';

/// How the next rectangle or note will be drawn. Editing one that is already on
/// the sheet writes to the object instead; see `subject` below.
export type RectStyle = { stroke: 'solid' | 'dashed'; strokeWidth: number };
export type TextStyle = { fontSize: number };

export const DEFAULT_RECT_STYLE: RectStyle = { stroke: 'solid', strokeWidth: 1.4 };
export const DEFAULT_TEXT_STYLE: TextStyle = { fontSize: 13 };

const STROKE_WIDTHS = [0.8, 1.4, 2, 3, 4] as const;
const FONT_SIZES = [10, 13, 16, 20, 28] as const;

type Props = {
  toolMode: ToolMode;
  canEdit: boolean;
  /// The selected annotation, when there is one. The panel then edits that
  /// object rather than the defaults, which is the only reading that makes
  /// sense once something is selected: the controls are showing its values.
  selectedAnnotation: SchematicAnnotationDto | null;
  rectStyle: RectStyle;
  textStyle: TextStyle;
  onSetRectStyle: (style: RectStyle) => void;
  onSetTextStyle: (style: TextStyle) => void;
  /// The selected free-standing net label, when there is one.
  selectedLabel?: { name: string; mirrored: boolean } | null;
  canEditLabel?: boolean;
  onToggleLabelMirror?: () => void;
};


/// The right-hand panel: what the tool in hand can be adjusted to.
///
/// It shows one tool's settings at a time rather than every setting at once,
/// which is what makes it worth the space it takes over the drawing — the
/// controls on screen are the ones that apply to the next thing you do.
export function ToolSettingsPanel(props: Props) {
  const labelText = useLabel();
  const uiText = useText();
  const TOOL_TITLES: Record<ToolMode, string> = {
    select: uiText('ui.select'),
    move: uiText('ui.move'),
    wire: uiText('ui.wire'),
    label: uiText('ui.net_label_2'),
    hierlabel: uiText('ui.hierarchical_label_2'),
    noconnect: uiText('ui.no_connect'),
    rect: uiText('ui.rectangle'),
    text: uiText('ui.text_2'),
    module: uiText('ui.module_sheet'),
    delete: uiText('ui.delete'),
  };
  const TOOL_HINTS: Record<ToolMode, string> = {
    select: uiText('ui.drag_to_select_an_area_select_an'),
    move: uiText('ui.drag_a_symbol_or_selection_or_press'),
    wire: uiText('ui.click_pins_to_wire_them_or_click'),
    label: uiText('ui.click_near_a_pin_to_name_its'),
    hierlabel: uiText('ui.click_the_sheet_to_place_the_port'),
    noconnect: uiText('ui.click_an_unused_pin_to_toggle_its'),
    rect: uiText('ui.drag_to_draw_an_annotation_box'),
    text: uiText('ui.click_to_place_a_text_annotation'),
    module: uiText('ui.drag_a_green_box_on_the_sheet'),
    delete: uiText('ui.click_a_symbol_or_wire_to_delete'),
  };
  const selected = props.selectedAnnotation;
  // A selected object wins over the tool: the values shown are its own, so
  // changing them has to change it and not some future rectangle.
  const label = selected ? null : props.selectedLabel ?? null;
  const section: 'rect' | 'text' | 'netlabel' | ToolMode = selected ? selected.kind : label ? 'netlabel' : props.toolMode;
  const editingSelection = selected !== null || label !== null;

  const rectStyle: RectStyle = selected?.kind === 'rect'
    ? { stroke: selected.stroke, strokeWidth: selected.stroke_width }
    : props.rectStyle;
  const textStyle: TextStyle = selected?.kind === 'text'
    ? { fontSize: selected.font_size }
    : props.textStyle;

  // When simply browsing with the Select tool and nothing selected, stay out of
  // the way so the full schematic canvas remains unobstructed.
  if (props.toolMode === 'select' && !editingSelection) {
    return null;
  }

  return (
    <aside className="schematic-tool-panel" aria-label={uiText('ui.tool_settings')}>
      <h4>
        {editingSelection
          ? section === 'rect' ? uiText('ui.rectangle') : section === 'netlabel' ? uiText('ui.net_label_2') : uiText('ui.text_2')
          : TOOL_TITLES[props.toolMode]}
      </h4>
      <p className="schematic-tool-panel-scope">
        {editingSelection ? uiText('ui.edit_selection') : uiText('ui.defaults_for_new_objects')}
      </p>

      {section === 'rect' ? (
        <div className="schematic-tool-panel-body">
          <div className="schematic-tool-field">
            <span className="schematic-tool-field-label">{uiText('ui.line_style')}</span>
            <div className="schematic-tool-choice">
              {(
                [
                  { value: 'solid', label: uiText('ui.solid'), dash: 'none' },
                  { value: 'dashed', label: uiText('ui.dashed'), dash: '5 4' },
                ] as const
              ).map((option) => (
                <button
                  key={option.value}
                  type="button"
                  className={`schematic-tool-choice-button ${rectStyle.stroke === option.value ? 'schematic-tool-choice-button-active' : ''}`}
                  aria-pressed={rectStyle.stroke === option.value}
                  disabled={!props.canEdit}
                  onClick={() => props.onSetRectStyle({ ...rectStyle, stroke: option.value })}
                >
                  <svg viewBox="0 0 40 12" className="schematic-tool-choice-svg" aria-hidden="true">
                    <line
                      x1="3"
                      y1="6"
                      x2="37"
                      y2="6"
                      stroke="currentColor"
                      strokeWidth="2"
                      strokeDasharray={option.dash === 'none' ? undefined : option.dash}
                    />
                  </svg>
                  {option.label}
                </button>
              ))}
            </div>
          </div>

          <div className="schematic-tool-field">
            <label className="schematic-tool-field-label" htmlFor="schematic-rect-width">
              {uiText('ui.line_width')}
            </label>
            <div className="schematic-tool-inline">
              <input
                id="schematic-rect-width"
                type="range"
                min={0.5}
                max={6}
                step={0.1}
                value={rectStyle.strokeWidth}
                disabled={!props.canEdit}
                onChange={(event) =>
                  props.onSetRectStyle({ ...rectStyle, strokeWidth: Number(event.target.value) })
                }
              />
              <output className="schematic-tool-value">{rectStyle.strokeWidth.toFixed(1)}</output>
            </div>
            <div className="schematic-tool-choice">
              {STROKE_WIDTHS.map((width) => (
                <button
                  key={width}
                  type="button"
                  className={`schematic-tool-chip ${Math.abs(rectStyle.strokeWidth - width) < 0.05 ? 'schematic-tool-chip-active' : ''}`}
                  disabled={!props.canEdit}
                  onClick={() => props.onSetRectStyle({ ...rectStyle, strokeWidth: width })}
                >
                  {width}
                </button>
              ))}
            </div>
          </div>

          <svg viewBox="0 0 160 64" className="schematic-tool-preview" role="img" aria-label={uiText('ui.preview')}>
            <rect
              x="12"
              y="10"
              width="136"
              height="44"
              fill="none"
              stroke="#94a3b8"
              strokeWidth={rectStyle.strokeWidth}
              strokeDasharray={rectStyle.stroke === 'dashed' ? '6 5' : undefined}
            />
          </svg>
        </div>
      ) : null}

      {section === 'text' ? (
        <div className="schematic-tool-panel-body">
          <div className="schematic-tool-field">
            <label className="schematic-tool-field-label" htmlFor="schematic-text-size">
              {uiText('ui.text_size')}
            </label>
            <div className="schematic-tool-inline">
              <input
                id="schematic-text-size"
                type="range"
                min={8}
                max={40}
                step={1}
                value={textStyle.fontSize}
                disabled={!props.canEdit}
                onChange={(event) => props.onSetTextStyle({ fontSize: Number(event.target.value) })}
              />
              <output className="schematic-tool-value">{Math.round(textStyle.fontSize)}</output>
            </div>
            <div className="schematic-tool-choice">
              {FONT_SIZES.map((size) => (
                <button
                  key={size}
                  type="button"
                  className={`schematic-tool-chip ${Math.round(textStyle.fontSize) === size ? 'schematic-tool-chip-active' : ''}`}
                  disabled={!props.canEdit}
                  onClick={() => props.onSetTextStyle({ fontSize: size })}
                >
                  {size}
                </button>
              ))}
            </div>
          </div>

          <svg viewBox="0 0 160 64" className="schematic-tool-preview" role="img" aria-label={uiText('ui.preview')}>
            <text x="12" y="40" fontSize={textStyle.fontSize} fill="#475569">
              {labelText('note')}
            </text>
          </svg>
        </div>
      ) : null}

      {section === 'netlabel' && label ? (
        <div className="schematic-tool-panel-body">
          <div className="schematic-tool-field">
            <span className="schematic-tool-field-label">{uiText('ui.orientation')}</span>
            <div className="schematic-tool-choice">
              {([
                { mirrored: false, text: uiText('ui.right'), arrow: 'M4 6 H28 M22 2 L28 6 L22 10' },
                { mirrored: true, text: uiText('ui.left'), arrow: 'M36 6 H12 M18 2 L12 6 L18 10' },
              ] as const).map((option) => (
                <button
                  key={option.text}
                  type="button"
                  className={`schematic-tool-choice-button ${label.mirrored === option.mirrored ? 'schematic-tool-choice-button-active' : ''}`}
                  aria-pressed={label.mirrored === option.mirrored}
                  disabled={!props.canEditLabel}
                  onClick={() => {
                    if (label.mirrored !== option.mirrored) props.onToggleLabelMirror?.();
                  }}
                >
                  <svg viewBox="0 0 40 12" className="schematic-tool-choice-svg" aria-hidden="true">
                    <path d={option.arrow} fill="none" stroke="currentColor" strokeWidth="1.6" />
                  </svg>
                  {option.text}
                </button>
              ))}
            </div>
          </div>
          <p className="schematic-tool-panel-hint">{uiText('ui.press_x_to_mirror_the_label_while')}</p>
        </div>
      ) : null}

      {!editingSelection ? <p className="schematic-tool-panel-hint">{TOOL_HINTS[props.toolMode]}</p> : null}
    </aside>
  );
}
