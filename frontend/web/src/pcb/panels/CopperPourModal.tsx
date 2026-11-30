import { useState } from 'react';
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
  const [applying, setApplying] = useState(false);
  const [failed, setFailed] = useState(false);
  const [mode, setModeState] = useState<PourOutlineMode>(lastOutlineMode);
  const setMode = (next: PourOutlineMode) => {
    lastOutlineMode = next;
    setModeState(next);
  };
  const { settings } = props;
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
    <Modal title="ベタ（ゾーン）" onClose={props.onClose} className="pcb-pour-dialog">
      <form
        className="overlay-content pcb-pour-form"
        onSubmit={(event) => {
          event.preventDefault();
          void apply();
        }}
      >
        <div className="pcb-pour-mode" role="radiogroup" aria-label="ベタの範囲">
          {([
            ['rectangle', '矩形を描く'],
            ['polygon', '多角形を描く'],
            ['board', '基板全体'],
          ] as const).map(([id, label]) => (
            <label key={id} className="pcb-pour-check">
              <input type="radio" name="pour-outline" checked={mode === id} onChange={() => setMode(id)} />
              {label}
            </label>
          ))}
        </div>
        <div className="pcb-pour-grid">
          <label className="pcb-pour-field">
            <span>ネット</span>
            <select value={net} onChange={(event) => set({ net: event.target.value })} disabled={props.netNames.length === 0}>
              {props.netNames.length === 0 ? <option value="">(no nets)</option> : null}
              {props.netNames.map((name) => (
                <option key={name} value={name}>{name}</option>
              ))}
            </select>
          </label>
          <label className="pcb-pour-field">
            <span>層</span>
            <select value={settings.layer} onChange={(event) => set({ layer: event.target.value as PcbLayerId })}>
              {copperStackup(props.layerCount).map((id) => (
                <option key={id} value={id}>{layerLabel(id)} · {layerLongLabel(id)}</option>
              ))}
            </select>
          </label>
          <label className="pcb-pour-field">
            <span>クリアランス</span>
            <span className="pcb-pour-unit">
              <input
                type="number"
                step="0.05"
                min="0.05"
                aria-label="クリアランス (mm)"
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
            <span>基板端からの距離</span>
            <span className="pcb-pour-unit">
              <input
                type="number"
                step="0.05"
                min="0"
                aria-label="基板端クリアランス (mm)"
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
          サーマルリリーフ
        </label>
        {mode !== 'board' ? (
          <label className="pcb-pour-check" title="外形だけ置いて、配線が終わってからベタを入れる">
            <input type="checkbox" checked={settings.outlineOnly ?? false} onChange={(event) => set({ outlineOnly: event.target.checked })} />
            外形だけ置く（ベタはあとで入れる）
          </label>
        ) : null}

        {!props.hasBoardOutline ? (
          <p className="pcb-pour-error" role="alert">
            基板外形がまだありません。ベタは基板外形で切り抜くため、先に外形を作成してください。{' '}
            <button type="button" className="pcb-pour-button" onClick={props.onOpenOutlineTool}>基板外形ツールを開く</button>
          </p>
        ) : null}
        {failed ? <p className="pcb-pour-error" role="alert">{props.status}</p> : null}

        <div className="pcb-pour-actions">
          <button type="button" className="pcb-pour-button" onClick={props.onClose}>キャンセル</button>
          <button type="submit" className="pcb-pour-button pcb-pour-button-primary" disabled={applying || !net}>
            {applying
              ? '充填中…'
              : mode === 'board' ? '基板全体にベタ' : mode === 'rectangle' ? '矩形を描く' : '多角形を描く'}
          </button>
        </div>
      </form>
    </Modal>
  );
}
