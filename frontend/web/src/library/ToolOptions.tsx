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
  if (tool === 'pin') {
    return (
      <div className="libed-options" aria-label="ピンの設定">
        <label className="libed-option">
          <span>向き</span>
          <select value={String(pin.angle)} onChange={(e) => onPin({ ...pin, angle: Number(e.target.value) })} title="R で回転">
            {PIN_ORIENTATIONS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
        </label>
        <NumberField label="長さ" value={pin.length} unit="mm" onChange={(length) => onPin({ ...pin, length })} />
        <label className="libed-option">
          <span>種類</span>
          <select value={pin.type} onChange={(e) => onPin({ ...pin, type: e.target.value })}>
            {PIN_TYPES.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
        </label>
        <label className="libed-option">
          <span>名前</span>
          <input
            className="libed-option-text"
            value={pin.name}
            onChange={(e) => onPin({ ...pin, name: e.target.value })}
            placeholder="空欄可"
            spellCheck={false}
          />
        </label>
      </div>
    );
  }
  if (tool === 'pad') {
    return (
      <div className="libed-options" aria-label="パッドの設定">
        <div className="libed-segmented" role="group" aria-label="実装">
          {(['smd', 'tht'] as const).map((mount) => (
            <button
              key={mount}
              type="button"
              aria-pressed={pad.mount === mount}
              className={pad.mount === mount ? 'libed-segment-active' : ''}
              onClick={() => onPad(DEFAULT_PAD[mount])}
            >
              {mount === 'smd' ? '表面実装' : 'スルーホール'}
            </button>
          ))}
        </div>
        <label className="libed-option">
          <span>形状</span>
          <select value={pad.shape} onChange={(e) => onPad({ ...pad, shape: e.target.value })}>
            {PAD_SHAPES.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
        </label>
        <NumberField label="幅" value={pad.width} unit="mm" onChange={(width) => onPad({ ...pad, width })} />
        <NumberField label="高さ" value={pad.height} unit="mm" onChange={(height) => onPad({ ...pad, height })} />
        {pad.mount === 'tht' ? <NumberField label="穴径" value={pad.drill} unit="mm" onChange={(drill) => onPad({ ...pad, drill })} /> : null}
      </div>
    );
  }
  if (isFootprint && (tool === 'line' || tool === 'rect' || tool === 'circle' || tool === 'polygon')) {
    return (
      <div className="libed-options" aria-label="シルクの設定">
        <NumberField label="線幅" value={silk.width} unit="mm" onChange={(width) => onSilk({ ...silk, width })} />
        <label className="libed-option">
          <span>面</span>
          <select value={silk.side} onChange={(e) => onSilk({ ...silk, side: e.target.value as SilkTemplate['side'] })}>
            <option value="front">表</option>
            <option value="back">裏</option>
          </select>
        </label>
      </div>
    );
  }
  return null;
}
