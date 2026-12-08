import { useText } from './language';
import type { ReactNode } from 'react';

export type GridPreset = { value: number; label: string };

type Props = {
  /// Unique per editor, for the controls' ids.
  idPrefix: string;
  visible: boolean;
  onVisibleChange: (visible: boolean) => void;
  snap: boolean;
  onSnapChange: (snap: boolean) => void;
  /// Grid pitch in the editor's own units; the presets carry their labels.
  value: number;
  onValueChange: (value: number) => void;
  presets: GridPreset[];
  /// "間隔" by default; the PCB says "基準間隔" while its grid follows zoom.
  valueLabel?: string;
  /// Editor-specific options shown under the common ones.
  children?: ReactNode;
};

/// Grid display, pitch and snapping, the same in every editor (PCB, symbol,
/// footprint). The grid is shown by default; hiding it does not stop snapping.
export function GridSettings(props: Props) {
  const uiText = useText();
  const known = props.presets.some((preset) => Math.abs(preset.value - props.value) < 1e-9);
  return (
    <div className="grid-settings">
      <label className="grid-settings-toggle" htmlFor={`${props.idPrefix}-grid-visible`}>
        <input
          id={`${props.idPrefix}-grid-visible`}
          type="checkbox"
          checked={props.visible}
          onChange={(event) => props.onVisibleChange(event.target.checked)}
        />
        <span>{uiText('グリッドを表示', 'Show grid')}</span>
      </label>
      <label className="grid-settings-row" htmlFor={`${props.idPrefix}-grid-size`}>
        <span>{props.valueLabel ?? uiText('間隔', 'Spacing')}</span>
        <select
          id={`${props.idPrefix}-grid-size`}
          value={String(props.value)}
          onChange={(event) => props.onValueChange(Number(event.target.value))}
        >
          {known ? null : <option value={String(props.value)}>{props.value}</option>}
          {props.presets.map((preset) => (
            <option key={preset.value} value={String(preset.value)}>{preset.label}</option>
          ))}
        </select>
      </label>
      <label className="grid-settings-toggle" htmlFor={`${props.idPrefix}-grid-snap`}>
        <input
          id={`${props.idPrefix}-grid-snap`}
          type="checkbox"
          checked={props.snap}
          onChange={(event) => props.onSnapChange(event.target.checked)}
        />
        <span>{uiText('グリッドにスナップ', 'Snap to grid')}</span>
      </label>
      {props.children}
    </div>
  );
}
