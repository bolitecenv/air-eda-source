import { useLabel } from '../../common/labels';
import { useLayoutEffect, useRef, useState } from 'react';
import { useText } from '../../common/language';
import { layerColor } from '../pcbHelpers';
import { Modal } from '../../common/Modal';
import { copperStackup, layerLabel, layerLongLabel, type PcbLayerId } from '../types';

export type PourSettings = {
  /// Empty until the operator picks one; the first net is offered meanwhile.
  net: string;
  layer: PcbLayerId;
  clearance: number;
  edgeClearance: number;
  thermalRelief: boolean;
  /// Place the outline only and fill it later (after routing).
  outlineOnly?: boolean;
};

export const DEFAULT_POUR_SETTINGS: PourSettings = {
  net: '',
  layer: 'back_copper',
  clearance: 2.5,
  edgeClearance: 2.5,
  thermalRelief: true,
};

/// Where the pour goes: the whole board (one pour per net and layer), or an
/// outline drawn on the canvas — a rectangle or polygon that may enclose the
/// whole board, KiCad-style; the server cuts it to the board edge.
export type PourOutlineMode = 'board' | 'rectangle' | 'polygon';

type Props = {
  settings: PourSettings;
  onChange: (settings: PourSettings) => void;
  netNames: string[];
  layerCount: number;
  /// The board has an edge to cut the copper to. The server refuses a zone
  /// without one, so say so here, before an outline is drawn and thrown away.
  hasBoardOutline: boolean;
  onOpenOutlineTool: () => void;
  /// Status line from the controller, shown when a pour is refused.
  status: string;
  onApply: (settings: PourSettings) => Promise<boolean>;
  /// Start drawing a zone outline on the canvas with these settings.
  onDraw: (shape: 'rectangle' | 'polygon', settings: PourSettings) => void;
  onClose: () => void;
};

/// The outline mode last used, kept across openings of the dialog.
let lastOutlineMode: PourOutlineMode = 'rectangle';

/// Opened from the pour button in the tool rail, before a zone is drawn, as
/// KiCad's zone properties are. The pour itself — outline, clearances, thermal
/// spokes — is computed by the server; this only collects what to ask for.
export function CopperPourModal(props: Props) {
  const labelText = useLabel();
  const uiText = useText();
  const [applying, setApplying] = useState(false);
  const [failed, setFailed] = useState(false);
  const [mode, setModeState] = useState<PourOutlineMode>(lastOutlineMode);
  const setMode = (next: PourOutlineMode) => {
    lastOutlineMode = next;
    setModeState(next);
  };
  const { settings } = props;
  const selectedLayer = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    selectedLayer.current?.scrollIntoView({ block: 'nearest' });
  }, [settings.layer]);
  const net = settings.net || props.netNames[0] || '';
  const set = (patch: Partial<PourSettings>) => props.onChange({ ...settings, ...patch });

  async function apply() {
    if (mode !== 'board') {
      props.onDraw(mode, { ...settings, net });
      props.onClose();
      return;
    }
    setApplying(true);
    setFailed(false);
    const ok = await props.onApply({ ...settings, net });
    setApplying(false);
    if (ok) props.onClose();
    else setFailed(true);
  }

  return (
    <Modal title={uiText('ベタ（ゾーン）', 'Copper Pour (Zone)')} onClose={props.onClose} className="pcb-pour-dialog project-light">
      <form
        className="overlay-content pcb-pour-form"
        onSubmit={(event) => {
          event.preventDefault();
          void apply();
        }}
      >
        <div className="pcb-pour-mode" role="radiogroup" aria-label={uiText('ベタの範囲', 'Pour region')}>
          {([
            ['rectangle', uiText('矩形を描く', 'Draw rectangle')],
            ['polygon', uiText('多角形を描く', 'Draw polygon')],
            ['board', uiText('基板全体', 'Entire board')],
          ] as const).map(([id, label]) => (
            <label key={id} className="pcb-pour-check">
              <input type="radio" name="pour-outline" checked={mode === id} onChange={() => setMode(id)} />
              {label}
            </label>
          ))}
        </div>
        <div className="pcb-pour-grid">
          <label className="pcb-pour-field">
            <span>{uiText('ネット', 'Net')}</span>
            <select value={net} onChange={(event) => set({ net: event.target.value })} disabled={props.netNames.length === 0}>
              {props.netNames.length === 0 ? <option value="">{labelText('noNets')}</option> : null}
              {props.netNames.map((name) => (
                <option key={name} value={name}>{name}</option>
              ))}
            </select>
          </label>
          <fieldset className="pcb-pour-layers">
            <legend>{uiText('レイヤー', 'Layer')}</legend>
            <div className="pcb-inspector-layer-list">
              {copperStackup(props.layerCount).map(id => (
                <label key={id} className={`pcb-inspector-layer-row pcb-inspector-layer-select${id === settings.layer ? ' is-active' : ''}`} title={layerLongLabel(id)}>
                  <input type="radio" name="pour-layer" ref={id === settings.layer ? selectedLayer : undefined} value={id} checked={id === settings.layer} onChange={() => set({ layer: id })} />
                  <i aria-hidden="true" style={{ background: layerColor(id) }} />
                  {layerLabel(id)}
                  <small>{layerLongLabel(id) === layerLabel(id) ? uiText('内層', 'Inner copper') : layerLongLabel(id)}</small>
                </label>
              ))}
            </div>
          </fieldset>
          <label className="pcb-pour-field">
            <span>{uiText('クリアランス', 'Clearance')}</span>
            <span className="pcb-pour-unit">
              <input
                type="number"
                step="0.05"
                min="0.05"
                aria-label={uiText('クリアランス (mm)', 'Clearance (mm)')}
                value={settings.clearance / 10}
                onChange={(event) => {
                  const mm = Number(event.target.value);
                  if (Number.isFinite(mm) && mm > 0) set({ clearance: mm * 10 });
                }}
              />
              mm
            </span>
          </label>
          <label className="pcb-pour-field">
            <span>{uiText('基板端からの距離', 'Board edge clearance')}</span>
            <span className="pcb-pour-unit">
              <input
                type="number"
                step="0.05"
                min="0"
                aria-label={uiText('基板端クリアランス (mm)', 'Board edge clearance (mm)')}
                value={settings.edgeClearance / 10}
                onChange={(event) => {
                  const mm = Number(event.target.value);
                  if (Number.isFinite(mm) && mm >= 0) set({ edgeClearance: mm * 10 });
                }}
              />
              mm
            </span>
          </label>
        </div>
        <label className="pcb-pour-check">
          <input type="checkbox" checked={settings.thermalRelief} onChange={(event) => set({ thermalRelief: event.target.checked })} />
          {uiText('サーマルリリーフ', 'Thermal relief')}
        </label>
        {mode !== 'board' ? (
          <label className="pcb-pour-check" title={uiText('外形だけ置いて、配線が終わってからベタを入れる', 'Place the outline only and fill it after routing is done')}>
            <input type="checkbox" checked={settings.outlineOnly ?? false} onChange={(event) => set({ outlineOnly: event.target.checked })} />
            {uiText('外形だけ置く（ベタはあとで入れる）', 'Outline only (fill later)')}
          </label>
        ) : null}

        {!props.hasBoardOutline ? (
          <p className="pcb-pour-error" role="alert">
            {uiText('基板外形がまだありません。ベタは基板外形で切り抜くため、先に外形を作成してください。', 'No board outline yet. Create a board outline first because copper pours are clipped to it.')}{' '}
            <button type="button" className="pcb-pour-button" onClick={props.onOpenOutlineTool}>{uiText('基板外形ツールを開く', 'Open Board Outline tool')}</button>
          </p>
        ) : null}
        {failed ? <p className="pcb-pour-error" role="alert">{props.status}</p> : null}

        <div className="pcb-pour-actions">
          <button type="button" className="pcb-pour-button" onClick={props.onClose}>{uiText('キャンセル', 'Cancel')}</button>
          <button type="submit" className="pcb-pour-button pcb-pour-button-primary" disabled={applying || !net}>
            {applying
              ? uiText('充填中…', 'Filling…')
              : mode === 'board'
                ? uiText('基板全体にベタ', 'Fill entire board')
                : mode === 'rectangle'
                  ? uiText('矩形を描く', 'Draw rectangle')
                  : uiText('多角形を描く', 'Draw polygon')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
