import { useText } from '../common/language';
import { useEffect, useRef, useState } from 'react';
import { Modal } from '../common/Modal';
import type { ComponentDto } from './types';

/// What the properties dialog is open on. A label carries the name it shows
/// and, for a label written at a pin, that pin — renaming one of those moves
/// the pin to the new net rather than renaming a sheet object.
export type PropertiesTarget =
  | { kind: 'component'; component: ComponentDto }
  | { kind: 'label'; key: string; name: string; pin: string | null };

type Props = {
  target: PropertiesTarget;
  canEdit: boolean;
  busy: boolean;
  availableFootprints: string[];
  existingNets: string[];
  onApplyComponent: (componentId: string, changes: { value?: string; footprint_ref?: string }) => Promise<boolean>;
  onRenameLabel: (key: string, name: string) => Promise<void>;
  onClose: () => void;
};

/// The selected part's or label's settings, opened from the keyboard. Refdes
/// and symbol are shown but not edited here: no ChangeSet renames a refdes,
/// and a symbol change goes through the footprint/symbol mapping dialog where
/// its pin map can be checked.
export function PropertiesModal(props: Props) {
  const uiText = useText();
  const { target } = props;
  const firstFieldRef = useRef<HTMLInputElement | null>(null);
  const [value, setValue] = useState(target.kind === 'component' ? target.component.value : target.name);
  const [footprint, setFootprint] = useState(target.kind === 'component' ? target.component.footprint_ref ?? '' : '');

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
    const name = value.trim();
    if (name && name !== target.name) {
      await props.onRenameLabel(target.key, name);
    }
    props.onClose();
  }

  const title = target.kind === 'component' ? `Properties — ${target.component.refdes}` : 'Properties — ラベル';
  const blankFootprint = target.kind === 'component' && footprint.trim() === '' && Boolean(target.component.footprint_ref);
  const blankLabel = target.kind === 'label' && value.trim() === '';

  return (
    <Modal title={title} onClose={props.onClose} className="net-label-panel">
      <form
        className="overlay-content net-label-form"
        onSubmit={(event) => {
          event.preventDefault();
          void apply();
        }}
      >
        {target.kind === 'component' ? (
          <>
            <label className="net-label-field">
              <span>Reference</span>
              <input value={target.component.refdes} readOnly disabled />
            </label>
            <label className="net-label-field">
              <span>Value</span>
              <input
                ref={firstFieldRef}
                value={value}
                onChange={(event) => setValue(event.target.value)}
                disabled={!props.canEdit}
                spellCheck={false}
                autoComplete="off"
              />
            </label>
            <label className="net-label-field">
              <span>Footprint</span>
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
            <label className="net-label-field">
              <span>Symbol</span>
              <input value={target.component.symbol_ref ?? ''} readOnly disabled />
            </label>
            {blankFootprint ? <p className="net-label-hint">Footprint は空にできません。空のまま適用すると変更しません。</p> : null}
          </>
        ) : (
          <>
            <label className="net-label-field">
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
              <p className="net-label-hint">{uiText('接続先ピン', 'Target pin')} <code>{target.pin}</code></p>
            ) : null}
            <p className="net-label-hint">
              {props.existingNets.includes(value.trim()) && value.trim() !== target.name
                ? `既存のネット "${value.trim()}" と同じ名前になり、接続されます。`
                : '同じ名前のラベルは同じネットとして接続されます。'}
            </p>
          </>
        )}
        <div className="net-label-actions">
          <button type="button" onClick={props.onClose}>{uiText('取消', 'Cancel')}</button>
          <button type="submit" className="net-label-apply" disabled={!props.canEdit || props.busy || blankLabel}>{uiText('適用', 'Apply')}</button>
        </div>
      </form>
    </Modal>
  );
}
