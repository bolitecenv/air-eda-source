import { useLabel } from '../common/labels';
import { useEffect, useRef, useState } from 'react';
import { useText } from '../common/language';
import { Modal } from '../common/Modal';
import type { ComponentDto, ModulePortDto } from './types';

/// What the properties dialog is open on. A label carries the name it shows
/// and, for a label written at a pin, that pin — renaming one of those moves
/// the pin to the new net rather than renaming a sheet object.
export type PropertiesTarget =
  | { kind: 'component'; component: ComponentDto }
  | { kind: 'label'; key: string; name: string; pin: string | null }
  | {
      kind: 'module';
      moduleId: string;
      instanceId: string;
      refdes: string;
      name: string;
      x: number;
      y: number;
      width: number;
      height: number;
    }
  | { kind: 'port'; moduleId: string; port: ModulePortDto };

type Props = {
  target: PropertiesTarget;
  canEdit: boolean;
  busy: boolean;
  availableFootprints: string[];
  existingNets: string[];
  onApplyComponent: (componentId: string, changes: { value?: string; footprint_ref?: string }) => Promise<boolean>;
  onRenameLabel: (key: string, name: string) => Promise<void>;
  onRenameModule: (moduleId: string, name: string) => Promise<boolean>;
  onResizeModuleInstance: (instanceId: string, x: number, y: number, size: { width: number; height: number }) => void;
  onUpdateModulePort: (moduleId: string, portId: string, port: ModulePortDto) => Promise<boolean>;
  onClose: () => void;
};

const DIRECTIONS: Array<ModulePortDto['direction']> = [
  'input',
  'output',
  'bidirectional',
  'power_in',
  'power_out',
  'passive',
];

const SIGNAL_TYPES: Array<ModulePortDto['signal_type']> = [
  'digital',
  'analog',
  'clock',
  'reset',
  'power',
  'ground',
  'unspecified',
];

/// The selected part's, module's, port's, or label's properties (opened with E).
export function PropertiesModal(props: Props) {
  const labelText = useLabel();
  const uiText = useText();
  const { target } = props;
  const firstFieldRef = useRef<HTMLInputElement | null>(null);
  const [value, setValue] = useState(
    target.kind === 'component'
      ? target.component.value
      : target.kind === 'port'
        ? target.port.name
        : target.name,
  );
  const [footprint, setFootprint] = useState(target.kind === 'component' ? target.component.footprint_ref ?? '' : '');
  const [widthInput, setWidthInput] = useState(target.kind === 'module' ? String(Math.round(target.width)) : '180');
  const [heightInput, setHeightInput] = useState(target.kind === 'module' ? String(Math.round(target.height)) : '80');
  const [direction, setDirection] = useState<ModulePortDto['direction']>(
    target.kind === 'port' ? target.port.direction : 'input',
  );
  const [signalType, setSignalType] = useState<ModulePortDto['signal_type']>(
    target.kind === 'port' ? target.port.signal_type : 'digital',
  );
  const [required, setRequired] = useState(target.kind === 'port' ? target.port.required : false);

  useEffect(() => {
    firstFieldRef.current?.focus();
    firstFieldRef.current?.select();
  }, []);

  async function apply() {
    if (target.kind === 'component') {
      const changes: { value?: string; footprint_ref?: string } = {};
      if (value !== target.component.value) changes.value = value;
      if (footprint.trim() !== (target.component.footprint_ref ?? '')) changes.footprint_ref = footprint;
      if (await props.onApplyComponent(target.component.id, changes)) props.onClose();
      return;
    }

    if (target.kind === 'module') {
      const nextName = value.trim();
      if (!nextName) return;
      if (nextName !== target.name) {
        const renamed = await props.onRenameModule(target.moduleId, nextName);
        if (!renamed) return;
      }
      const parsedW = Number(widthInput);
      const parsedH = Number(heightInput);
      const nextWidth = Math.max(180, Math.round(Number.isFinite(parsedW) ? parsedW : target.width));
      const nextHeight = Math.max(80, Math.round(Number.isFinite(parsedH) ? parsedH : target.height));
      if (nextWidth !== Math.round(target.width) || nextHeight !== Math.round(target.height)) {
        props.onResizeModuleInstance(target.instanceId, target.x, target.y, {
          width: nextWidth,
          height: nextHeight,
        });
      }
      props.onClose();
      return;
    }

    if (target.kind === 'port') {
      const nextName = value.trim();
      if (!nextName) return;
      const changed =
        nextName !== target.port.name
        || direction !== target.port.direction
        || signalType !== target.port.signal_type
        || required !== target.port.required;
      if (!changed) {
        props.onClose();
        return;
      }
      const ok = await props.onUpdateModulePort(target.moduleId, target.port.id, {
        ...target.port,
        name: nextName,
        direction,
        signal_type: signalType,
        required,
      });
      if (ok) props.onClose();
      return;
    }

    const name = value.trim();
    if (name && name !== target.name) {
      await props.onRenameLabel(target.key, name);
    }
    props.onClose();
  }

  const title =
    target.kind === 'component'
      ? uiText(`プロパティ — ${target.component.refdes}`, `Properties — ${target.component.refdes}`)
      : target.kind === 'module'
        ? uiText(`モジュールプロパティ — ${target.refdes}`, `Module Properties — ${target.refdes}`)
        : target.kind === 'port'
          ? uiText(`階層ラベルプロパティ — ${target.port.name}`, `Port Properties — ${target.port.name}`)
          : uiText('ラベルプロパティ', 'Label Properties');

  const blankFootprint = target.kind === 'component' && footprint.trim() === '' && Boolean(target.component.footprint_ref);
  const blankName = target.kind !== 'component' && value.trim() === '';

  return (
    <Modal title={title} onClose={props.onClose} className="schematic-create-module-dialog project-light">
      <form
        className="overlay-content schematic-create-module-form"
        onSubmit={(event) => {
          event.preventDefault();
          void apply();
        }}
      >
        {target.kind === 'component' ? (
          <>
            <label className="schematic-create-module-field">
              <span>{labelText('reference')}</span>
              <input value={target.component.refdes} readOnly disabled />
            </label>
            <label className="schematic-create-module-field">
              <span>{labelText('value')}</span>
              <input
                ref={firstFieldRef}
                value={value}
                onChange={(event) => setValue(event.target.value)}
                disabled={!props.canEdit}
                spellCheck={false}
                autoComplete="off"
              />
            </label>
            <label className="schematic-create-module-field">
              <span>{labelText('footprintField')}</span>
              <input
                value={footprint}
                onChange={(event) => setFootprint(event.target.value)}
                disabled={!props.canEdit}
                list="properties-footprints"
                spellCheck={false}
                autoComplete="off"
              />
              <datalist id="properties-footprints">
                {props.availableFootprints.map((ref) => <option key={ref} value={ref} />)}
              </datalist>
            </label>
            <label className="schematic-create-module-field">
              <span>{labelText('symbolField')}</span>
              <input value={target.component.symbol_ref ?? ''} readOnly disabled />
            </label>
            {blankFootprint ? (
              <p className="schematic-create-module-meta">
                {uiText('Footprint は空にできません。空のまま適用すると変更しません。', 'Footprint cannot be blank; leaving it blank keeps the current value.')}
              </p>
            ) : null}
          </>
        ) : target.kind === 'module' ? (
          <>
            <label className="schematic-create-module-field">
              <span>{labelText('reference')}</span>
              <input value={target.refdes} readOnly disabled />
            </label>
            <label className="schematic-create-module-field">
              <span>{uiText('モジュール名', 'Module name')}</span>
              <input
                ref={firstFieldRef}
                value={value}
                onChange={(event) => setValue(event.target.value)}
                disabled={!props.canEdit}
                spellCheck={false}
                autoComplete="off"
              />
            </label>
            <div className="schematic-create-module-row">
              <label className="schematic-create-module-field">
                <span>{uiText('幅 (Width)', 'Width')}</span>
                <input
                  type="number"
                  min={180}
                  step={20}
                  value={widthInput}
                  onChange={(event) => setWidthInput(event.target.value)}
                  disabled={!props.canEdit}
                />
              </label>
              <label className="schematic-create-module-field">
                <span>{uiText('高さ (Height)', 'Height')}</span>
                <input
                  type="number"
                  min={80}
                  step={20}
                  value={heightInput}
                  onChange={(event) => setHeightInput(event.target.value)}
                  disabled={!props.canEdit}
                />
              </label>
            </div>
            <p className="schematic-create-module-meta">
              {uiText(
                'モジュール名を変更すると、同じモジュールを参照するすべてのシートブロックに反映されます。',
                'Renaming updates all instances of this module.',
              )}
            </p>
          </>
        ) : target.kind === 'port' ? (
          <>
            <label className="schematic-create-module-field">
              <span>{uiText('ポート名', 'Port name')}</span>
              <input
                ref={firstFieldRef}
                value={value}
                onChange={(event) => setValue(event.target.value)}
                disabled={!props.canEdit}
                spellCheck={false}
                autoComplete="off"
              />
            </label>
            <div className="schematic-create-module-row">
              <label className="schematic-create-module-field">
                <span>{uiText('方向', 'Direction')}</span>
                <select
                  value={direction}
                  onChange={(event) => setDirection(event.target.value as ModulePortDto['direction'])}
                  disabled={!props.canEdit}
                >
                  {DIRECTIONS.map((dir) => <option key={dir} value={dir}>{dir}</option>)}
                </select>
              </label>
              <label className="schematic-create-module-field">
                <span>{uiText('信号種別', 'Signal type')}</span>
                <select
                  value={signalType}
                  onChange={(event) => setSignalType(event.target.value as ModulePortDto['signal_type'])}
                  disabled={!props.canEdit}
                >
                  {SIGNAL_TYPES.map((sig) => <option key={sig} value={sig}>{sig}</option>)}
                </select>
              </label>
            </div>
            <label className="schematic-create-module-check">
              <input
                type="checkbox"
                checked={required}
                onChange={(event) => setRequired(event.target.checked)}
                disabled={!props.canEdit}
              />
              <span>{uiText('必須ポート (required)', 'Required port')}</span>
            </label>
          </>
        ) : (
          <>
            <label className="schematic-create-module-field">
              <span>{uiText('ネット名', 'Net name')}</span>
              <input
                ref={firstFieldRef}
                value={value}
                onChange={(event) => setValue(event.target.value)}
                disabled={!props.canEdit}
                list="properties-nets"
                spellCheck={false}
                autoComplete="off"
              />
              <datalist id="properties-nets">
                {props.existingNets.map((net) => <option key={net} value={net} />)}
              </datalist>
            </label>
            {target.pin ? (
              <p className="schematic-create-module-meta">
                {uiText('接続先ピン', 'Target pin')}: <code>{target.pin}</code>
              </p>
            ) : null}
            <p className="schematic-create-module-meta">
              {props.existingNets.includes(value.trim()) && value.trim() !== target.name
                ? uiText(`既存のネット "${value.trim()}" と同じ名前になり、接続されます。`, `Will join existing net "${value.trim()}".`)
                : uiText('同じ名前のラベルは同じネットとして接続されます。', 'Labels with the same name share a net.')}
            </p>
          </>
        )}
        <div className="schematic-create-module-actions">
          <button type="button" className="schematic-fp-btn schematic-fp-btn-secondary" onClick={props.onClose}>
            {uiText('キャンセル', 'Cancel')}
          </button>
          <button type="submit" className="schematic-fp-btn" disabled={!props.canEdit || props.busy || blankName}>
            {uiText('適用', 'Apply')}
          </button>
        </div>
      </form>
    </Modal>
  );
}
