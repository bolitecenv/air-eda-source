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
    select: uiText('選択', 'Select'),
    move: uiText('移動', 'Move'),
    wire: uiText('配線', 'Wire'),
    label: uiText('ネットラベル', 'Net Label'),
    hierlabel: uiText('階層ラベル', 'Hierarchical Label'),
    noconnect: uiText('未接続', 'No Connect'),
    rect: uiText('矩形', 'Rectangle'),
    text: uiText('文字', 'Text'),
    module: uiText('モジュール配置', 'Module Sheet'),
    delete: uiText('削除', 'Delete'),
  };
  const TOOL_HINTS: Record<ToolMode, string> = {
    select: uiText('ドラッグで範囲選択。オブジェクトを選ぶとここに設定が出ます。', 'Drag to select an area. Select an object to see its settings here.'),
    move: uiText('シンボルや選択グループをドラッグ、または選択中に M キーでまとめて移動します（クリックで確定、Esc で取消）。', 'Drag a symbol or selection, or press M with a selection to move it together (click to place, Esc to cancel).'),
    wire: uiText('ピンからピンへクリックで結線。階層ラベルをクリックするとそれとピンをつなげます。ダブルクリックで終了、Esc で取消。', 'Click pins to wire them, or click a hierarchical label to connect it to a pin. Double-click to finish or press Esc to cancel.'),
    label: uiText('ピンの近くをクリックしてネット名を付けます。', 'Click near a pin to name its net.'),
    hierlabel: uiText('シートをクリックした位置に置きます。丸く光ったピンにつながります。Esc で取消。', 'Click the sheet to place the port. It connects to the highlighted pin. Press Esc to cancel.'),
    noconnect: uiText('未使用のピンをクリックして × を付けます。もう一度クリックで外します。× のピンはデザインチェックで未接続として警告されません。', 'Click an unused pin to toggle its no-connect mark. Marked pins are excluded from unconnected-pin warnings.'),
    rect: uiText('ドラッグで枠を描きます。回路には影響しません。', 'Drag to draw an annotation box.'),
    text: uiText('クリックした位置に注記を書きます。回路には影響しません。', 'Click to place a text annotation.'),
    module: uiText('シート上をドラッグして緑枠を描くと、モジュール名を入力して作成・移動できます。', 'Drag a green box on the sheet to create a module and open its schematic.'),
    delete: uiText('クリックしたシンボル・配線を削除します。', 'Click a symbol or wire to delete it.'),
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
    <aside className="schematic-tool-panel" aria-label={uiText('ツール設定', 'Tool settings')}>
      <h4>
        {editingSelection
          ? section === 'rect' ? uiText('矩形', 'Rectangle') : section === 'netlabel' ? uiText('ネットラベル', 'Net Label') : uiText('文字', 'Text')
          : TOOL_TITLES[props.toolMode]}
      </h4>
      <p className="schematic-tool-panel-scope">
        {editingSelection ? uiText('選択中のオブジェクトを編集', 'Edit selection') : uiText('次に描くものの既定値', 'Defaults for new objects')}
      </p>

      {section === 'rect' ? (
        <div className="schematic-tool-panel-body">
          <div className="schematic-tool-field">
            <span className="schematic-tool-field-label">{uiText('線種', 'Line style')}</span>
            <div className="schematic-tool-choice">
              {(
                [
                  { value: 'solid', label: uiText('実線', 'Solid'), dash: 'none' },
                  { value: 'dashed', label: uiText('点線', 'Dashed'), dash: '5 4' },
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
              {uiText('線幅', 'Line width')}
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

          <svg viewBox="0 0 160 64" className="schematic-tool-preview" role="img" aria-label={uiText('プレビュー', 'Preview')}>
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
              {uiText('文字サイズ', 'Text size')}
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

          <svg viewBox="0 0 160 64" className="schematic-tool-preview" role="img" aria-label={uiText('プレビュー', 'Preview')}>
            <text x="12" y="40" fontSize={textStyle.fontSize} fill="#475569">
              {labelText('note')}
            </text>
          </svg>
        </div>
      ) : null}

      {section === 'netlabel' && label ? (
        <div className="schematic-tool-panel-body">
          <div className="schematic-tool-field">
            <span className="schematic-tool-field-label">{uiText('向き', 'Orientation')}</span>
            <div className="schematic-tool-choice">
              {([
                { mirrored: false, text: uiText('右向き', 'Right'), arrow: 'M4 6 H28 M22 2 L28 6 L22 10' },
                { mirrored: true, text: uiText('左向き', 'Left'), arrow: 'M36 6 H12 M18 2 L12 6 L18 10' },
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
          <p className="schematic-tool-panel-hint">{uiText('X キーでも左右反転できます。接続点は動きません。', 'Press X to mirror the label while keeping its connection point in place.')}</p>
        </div>
      ) : null}

      {!editingSelection ? <p className="schematic-tool-panel-hint">{TOOL_HINTS[props.toolMode]}</p> : null}
    </aside>
  );
}
