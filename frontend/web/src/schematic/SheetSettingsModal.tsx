import { useText } from '../common/language';
import { Modal } from '../common/Modal';
import type { SchematicPageDto } from './types';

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
  onClose: () => void;
};

const MM_PER_MIL = 0.0254;

/// Everything about the sheet itself rather than about the circuit on it.
export function SheetSettingsModal(props: Props) {
  const uiText = useText();
  if (!props.open) {
    return null;
  }

  return (
    <Modal
      title={uiText('シート設定', 'Sheet settings')}
      onClose={props.onClose}
      className="sheet-settings-panel project-light"
    >
      <div className="overlay-content sheet-settings-content">
        <section className="sheet-settings-section">
          <h4>{uiText('用紙 (Page)', 'Page')}</h4>
          <label className="sheet-settings-row" htmlFor="sheet-settings-page">
            <span>{uiText('サイズ', 'Size')}</span>
            <select
              id="sheet-settings-page"
              value={props.page?.name ?? ''}
              disabled={!props.canEditPage}
              onChange={(event) => {
                const preset = props.pagePresets.find((item) => item.name === event.target.value);
                props.onSelectPage(preset ?? null);
              }}
            >
              <option value="">{uiText('なし（無限シート）', 'None (infinite sheet)')}</option>
              {props.pagePresets.map((preset) => (
                <option key={preset.name} value={preset.name}>
                  {`${preset.name} — ${preset.width_mm}×${preset.height_mm} mm`}
                </option>
              ))}
            </select>
          </label>
          <p className="sheet-settings-caption">
            {props.page
              ? `${uiText('枠つき:', 'Page size:')} ${props.page.width_mm}×${props.page.height_mm} mm`
              : uiText('枠なし。どこまでも描けます。', 'Unbounded sheet.')}
          </p>
        </section>

        <section className="sheet-settings-section">
          <h4>{uiText('グリッド (Grid)', 'Grid')}</h4>
          <label className="sheet-settings-row" htmlFor="sheet-settings-grid-unit">
            <span>{uiText('単位', 'Units')}</span>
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
            <span>{uiText('間隔', 'Spacing')}</span>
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
            <span>{uiText('KiCad プリセット', 'KiCad presets')}</span>
            <select
              id="sheet-settings-grid-preset"
              value={props.selectedGridPresetMil ?? 'custom'}
              onChange={(event) => {
                if (event.target.value === 'custom') return;
                props.onSetGridPresetMil(Number(event.target.value));
              }}
            >
              <option value="custom">{uiText('カスタム', 'Custom')}</option>
              {props.gridPresetsMil.map((mil) => (
                <option key={mil} value={mil}>
                  {`${mil} mil (${(mil * MM_PER_MIL).toFixed(4)} mm)`}
                </option>
              ))}
            </select>
          </label>
          <p className="sheet-settings-caption">
            {uiText('現在:', 'Current:')} {Math.round(props.gridStepMil)} mil / {props.gridStepMm.toFixed(3)} {uiText('mm ・ ズーム', 'mm · Zoom')}{' '}
            {props.zoom.toFixed(2)}{uiText('x (Shift + ホイール)', 'x (Shift + wheel)')}
          </p>
        </section>
      </div>
    </Modal>
  );
}
