import type { SchematicPageDto } from './types';

/// How the sheet is tinted. Only the three things a reader actually notices:
/// what the paper is, how loud the grid is, and what colour the wires run in.
export type SheetColors = {
  background: string;
  grid: string;
  wire: string;
};

export const SHEET_COLOR_PRESETS: Array<{ name: string; label: string; colors: SheetColors }> = [
  { name: 'light', label: 'Light', colors: { background: '#f8fbff', grid: '#dbe4f4', wire: '#3d6cb1' } },
  { name: 'paper', label: 'Paper', colors: { background: '#fbf8f1', grid: '#e7dcc7', wire: '#8a5a2b' } },
  { name: 'mono', label: 'Mono', colors: { background: '#ffffff', grid: '#e6e6e6', wire: '#3f3f46' } },
  { name: 'mint', label: 'Mint', colors: { background: '#f4fbf8', grid: '#cfe8dd', wire: '#1f7a5c' } },
];

export const DEFAULT_SHEET_COLORS: SheetColors = SHEET_COLOR_PRESETS[0].colors;

type Props = {
  open: boolean;
  /// Page size is part of the drawing and lives with the project, so it is the
  /// one setting here that a read-only viewer cannot change.
  canEditPage: boolean;
  page: SchematicPageDto | null;
  pagePresets: SchematicPageDto[];
  onSelectPage: (page: SchematicPageDto | null) => void;
  gridUnit: 'mm' | 'mil';
  onSetGridUnit: (unit: 'mm' | 'mil') => void;
  gridStepMil: number;
  gridStepMm: number;
  gridPresetsMil: readonly number[];
  selectedGridPresetMil: number | null;
  onSetGridStep: (rawValue: string) => void;
  onSetGridPresetMil: (mil: number) => void;
  zoom: number;
  colors: SheetColors;
  onSetColors: (colors: SheetColors) => void;
  onClose: () => void;
};

const MM_PER_MIL = 0.0254;

/// Everything about the sheet itself rather than about the circuit on it.
///
/// These used to be a permanently docked panel over the drawing; they are
/// settings that are changed once and then left alone, so they buy their space
/// back by living in a dialog and letting the panel show the current tool.
export function SheetSettingsModal(props: Props) {
  if (!props.open) {
    return null;
  }

  const activePreset = SHEET_COLOR_PRESETS.find(
    (preset) =>
      preset.colors.background === props.colors.background
      && preset.colors.grid === props.colors.grid
      && preset.colors.wire === props.colors.wire,
  );

  return (
    <div className="overlay-backdrop" onClick={props.onClose}>
      <div
        className="overlay-panel sheet-settings-panel"
        role="dialog"
        aria-modal="true"
        aria-label="シート設定"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="overlay-header">
          <h3>シート設定</h3>
          <button type="button" className="overlay-close" onClick={props.onClose} aria-label="閉じる">
            ✕
          </button>
        </div>
        <div className="overlay-content sheet-settings-content">
          <section className="sheet-settings-section">
            <h4>用紙 (Page)</h4>
            <label className="sheet-settings-row" htmlFor="sheet-settings-page">
              <span>サイズ</span>
              <select
                id="sheet-settings-page"
                value={props.page?.name ?? ''}
                disabled={!props.canEditPage}
                onChange={(event) => {
                  const preset = props.pagePresets.find((item) => item.name === event.target.value);
                  props.onSelectPage(preset ?? null);
                }}
              >
                <option value="">なし（無限シート）</option>
                {props.pagePresets.map((preset) => (
                  <option key={preset.name} value={preset.name}>
                    {`${preset.name} — ${preset.width_mm}×${preset.height_mm} mm`}
                  </option>
                ))}
              </select>
            </label>
            <p className="sheet-settings-caption">
              {props.page
                ? `枠つき: ${props.page.width_mm}×${props.page.height_mm} mm`
                : '枠なし。どこまでも描けます。'}
            </p>
          </section>

          <section className="sheet-settings-section">
            <h4>グリッド (Grid)</h4>
            <label className="sheet-settings-row" htmlFor="sheet-settings-grid-unit">
              <span>単位</span>
              <select
                id="sheet-settings-grid-unit"
                value={props.gridUnit}
                onChange={(event) => props.onSetGridUnit(event.target.value as 'mm' | 'mil')}
              >
                <option value="mm">mm</option>
                <option value="mil">mil</option>
              </select>
            </label>
            <label className="sheet-settings-row" htmlFor="sheet-settings-grid-step">
              <span>間隔</span>
              <input
                id="sheet-settings-grid-step"
                type="number"
                min={props.gridUnit === 'mil' ? 1 : 0.0254}
                max={props.gridUnit === 'mil' ? 5000 : 127}
                step={props.gridUnit === 'mil' ? 1 : 0.001}
                value={
                  props.gridUnit === 'mil'
                    ? Math.round(props.gridStepMil)
                    : Number(props.gridStepMm.toFixed(3))
                }
                onChange={(event) => props.onSetGridStep(event.target.value)}
              />
            </label>
            <label className="sheet-settings-row" htmlFor="sheet-settings-grid-preset">
              <span>KiCad プリセット</span>
              <select
                id="sheet-settings-grid-preset"
                value={props.selectedGridPresetMil ?? 'custom'}
                onChange={(event) => {
                  if (event.target.value === 'custom') return;
                  props.onSetGridPresetMil(Number(event.target.value));
                }}
              >
                <option value="custom">カスタム</option>
                {props.gridPresetsMil.map((mil) => (
                  <option key={mil} value={mil}>
                    {`${mil} mil (${(mil * MM_PER_MIL).toFixed(4)} mm)`}
                  </option>
                ))}
              </select>
            </label>
            <p className="sheet-settings-caption">
              現在: {Math.round(props.gridStepMil)} mil / {props.gridStepMm.toFixed(3)} mm ・ ズーム{' '}
              {props.zoom.toFixed(2)}x (Shift + ホイール)
            </p>
          </section>

          <section className="sheet-settings-section">
            <h4>色合い (Colors)</h4>
            <div className="sheet-settings-presets">
              {SHEET_COLOR_PRESETS.map((preset) => (
                <button
                  key={preset.name}
                  type="button"
                  className={`sheet-settings-preset ${activePreset?.name === preset.name ? 'sheet-settings-preset-active' : ''}`}
                  aria-pressed={activePreset?.name === preset.name}
                  onClick={() => props.onSetColors(preset.colors)}
                >
                  <span className="sheet-settings-swatch" style={{ background: preset.colors.background }}>
                    <span className="sheet-settings-swatch-grid" style={{ background: preset.colors.grid }} />
                    <span className="sheet-settings-swatch-wire" style={{ background: preset.colors.wire }} />
                  </span>
                  {preset.label}
                </button>
              ))}
            </div>
            {(
              [
                { key: 'background', label: '背景' },
                { key: 'grid', label: 'グリッド' },
                { key: 'wire', label: '配線' },
              ] as const
            ).map((row) => (
              <label className="sheet-settings-row" key={row.key} htmlFor={`sheet-settings-color-${row.key}`}>
                <span>{row.label}</span>
                <input
                  id={`sheet-settings-color-${row.key}`}
                  type="color"
                  value={props.colors[row.key]}
                  onChange={(event) => props.onSetColors({ ...props.colors, [row.key]: event.target.value })}
                />
              </label>
            ))}
            <p className="sheet-settings-caption">
              表示だけの設定です。ブラウザに保存され、回路データには入りません。
            </p>
          </section>
        </div>
      </div>
    </div>
  );
}
