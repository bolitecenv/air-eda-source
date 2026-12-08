import { useText } from '../common/language';
import { useEffect, useRef } from 'react';

type Props = {
  open: boolean;
  value: string;
  /// Ports this module already has, offered for completion — labelling two
  /// pins with the same name joins them onto the same port, the way two
  /// hierarchical labels of the same text join in KiCad.
  existingPorts: string[];
  onChange: (value: string) => void;
  /// Confirms the name and takes the port in hand — nothing is placed until
  /// it is dropped on the sheet.
  onApply: () => void;
  onCancel: () => void;
};

/// Names a port before it is taken in hand, the same as a part is chosen from
/// the library before it follows the cursor. Where it lands — connecting a
/// pin, or nowhere in particular — is decided by the drop, not by anything
/// asked here.
export function HierLabelModal(props: Props) {
  const uiText = useText();
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (props.open) {
      inputRef.current?.focus();
      inputRef.current?.select();
    }
  }, [props.open]);

  if (!props.open) {
    return null;
  }

  const trimmed = props.value.trim();
  const known = props.existingPorts.includes(trimmed);

  return (
    <div className="overlay-backdrop" onClick={props.onCancel}>
      <div
        className="overlay-panel net-label-panel"
        role="dialog"
        aria-modal="true"
        aria-label={uiText('階層ラベル', 'Hierarchical label')}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="overlay-header">
          <h3>{uiText('階層ラベル', 'Hierarchical label')}</h3>
          <button type="button" className="overlay-close" onClick={props.onCancel} aria-label={uiText('閉じる', 'Close')}>
            ✕
          </button>
        </div>
        <form
          className="overlay-content net-label-form"
          onSubmit={(event) => {
            event.preventDefault();
            if (trimmed) {
              props.onApply();
            }
          }}
        >
          <label className="net-label-field" htmlFor="hier-label-name">
            <span>{uiText('ポート名', 'Port name')}</span>
            <input
              id="hier-label-name"
              ref={inputRef}
              value={props.value}
              onChange={(event) => props.onChange(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Escape') {
                  event.preventDefault();
                  props.onCancel();
                }
              }}
              list="hier-label-existing"
              placeholder={uiText('例: SWIO', 'e.g. SWIO')}
              autoComplete="off"
              spellCheck={false}
            />
            <datalist id="hier-label-existing">
              {props.existingPorts.map((name) => (
                <option key={name} value={name} />
              ))}
            </datalist>
          </label>

          <p className="net-label-hint">
            {trimmed === ''
              ? uiText('ポート名を入力してください。', 'Enter a port name.')
              : known
                ? uiText(`既存のポート "${trimmed}" を手に持ちます。クリックした位置に置き、丸く光ったピンにつながります。`, `Click to place the existing port “${trimmed}” on the highlighted pin.`)
                : uiText(`新しいポート "${trimmed}" を手に持ちます。クリックした位置に置き、丸く光ったピンにつながります。`, `Click to place the new port “${trimmed}” on the highlighted pin.`)}
          </p>

          <div className="net-label-actions">
            <button type="button" onClick={props.onCancel}>
              {uiText('取消', 'Cancel')}
            </button>
            <button type="submit" className="net-label-apply" disabled={trimmed === ''}>
              {uiText('手に持つ', 'Pick up')}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
