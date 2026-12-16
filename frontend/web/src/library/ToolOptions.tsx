import { useText } from '../common/language';
import { useLabel } from '../common/labels';
import {
  DEFAULT_PAD,
  PAD_SHAPES,
  PIN_ORIENTATIONS,
  PIN_TYPES,
  type PadTemplate,
  type PinTemplate,
  type SilkTemplate,
  type Tool,
} from './libraryEditorConfig';

type Props = {
  tool: Tool;
  isFootprint: boolean;
  pin: PinTemplate;
  pad: PadTemplate;
  silk: SilkTemplate;
  onPin: (next: PinTemplate) => void;
  onPad: (next: PadTemplate) => void;
  onSilk: (next: SilkTemplate) => void;
};

function NumberField({ label, value, unit, onChange, min = 0 }: { label: string; value: number; unit: string; onChange: (value: number) => void; min?: number }) {
  return (
    <label className="libed-option">
      <span>{label}</span>
      <input
        key={value}
        defaultValue={value}
        inputMode="decimal"
        onBlur={(e) => {
          const next = Number(e.currentTarget.value);
          if (Number.isFinite(next) && next > min) onChange(next); else e.currentTarget.value = String(value);
        }}
        onKeyDown={(e) => { if (e.key === 'Enter') e.currentTarget.blur(); }}
      />
      <span className="libed-unit">{unit}</span>
    </label>
  );
}

/// What the next placed pin, pad or silk stroke will be — KiCad's "new item"
/// defaults, shown beside the tool that uses them.
export function ToolOptions({ tool, isFootprint, pin, pad, silk, onPin, onPad, onSilk }: Props) {
  const labelText = useLabel();
  const t = useText();
  if (tool === 'pin') {
    return (
      <div className="libed-options" aria-label={labelText('pinSettings')}>
        <label className="libed-option">
          <span>{labelText('orientation')}</span>
          <select value={String(pin.angle)} onChange={(e) => onPin({ ...pin, angle: Number(e.target.value) })} title={labelText('pressRToRotate')}>
            {PIN_ORIENTATIONS.map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
          </select>
        </label>
        <NumberField label={labelText('length')} value={pin.length} unit="mm" onChange={(length) => onPin({ ...pin, length })} />
        <label className="libed-option">
          <span>{labelText('type')}</span>
          <select value={pin.type} onChange={(e) => onPin({ ...pin, type: e.target.value })}>
            {PIN_TYPES.map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
          </select>
        </label>
        <label className="libed-option">
          <span>{labelText('name')}</span>
          <input
            className="libed-option-text"
            value={pin.name}
            onChange={(e) => onPin({ ...pin, name: e.target.value })}
            placeholder={labelText('optional')}
            spellCheck={false}
          />
        </label>
      </div>
    );
  }
  if (tool === 'pad') {
    return (
      <div className="libed-options" aria-label={labelText('padSettings')}>
        <div className="libed-segmented" role="group" aria-label={labelText('mounting')}>
          {(['smd', 'tht'] as const).map((mount) => (
            <button
              key={mount}
              type="button"
              aria-pressed={pad.mount === mount}
              className={pad.mount === mount ? 'libed-segment-active' : ''}
              onClick={() => onPad(DEFAULT_PAD[mount])}
            >
              {t(mount === 'smd' ? 'library.mountSmd' : 'library.mountTht')}
            </button>
          ))}
        </div>
        <label className="libed-option">
          <span>{labelText('shape')}</span>
          <select value={pad.shape} onChange={(e) => onPad({ ...pad, shape: e.target.value })}>
            {PAD_SHAPES.map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
          </select>
        </label>
        <NumberField label={labelText('width')} value={pad.width} unit="mm" onChange={(width) => onPad({ ...pad, width })} />
        <NumberField label={labelText('height')} value={pad.height} unit="mm" onChange={(height) => onPad({ ...pad, height })} />
        {pad.mount === 'tht' ? <NumberField label={labelText('holeDiameter')} value={pad.drill} unit="mm" onChange={(drill) => onPad({ ...pad, drill })} /> : null}
      </div>
    );
  }
  if (isFootprint && (tool === 'line' || tool === 'rect' || tool === 'circle' || tool === 'polygon')) {
    return (
      <div className="libed-options" aria-label={labelText('silkscreenSettings')}>
        <NumberField label={labelText('lineWidth')} value={silk.width} unit="mm" onChange={(width) => onSilk({ ...silk, width })} />
        <label className="libed-option">
          <span>{labelText('side')}</span>
          <select value={silk.side} onChange={(e) => onSilk({ ...silk, side: e.target.value as SilkTemplate['side'] })}>
            <option value="front">{labelText('front')}</option>
            <option value="back">{labelText('back')}</option>
          </select>
        </label>
      </div>
    );
  }
  return null;
}
