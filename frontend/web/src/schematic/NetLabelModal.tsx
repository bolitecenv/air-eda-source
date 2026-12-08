import { useText } from '../common/language';
import { useEffect, useRef } from 'react';

type Props = {
  open: boolean;
  /// The pin the name will be attached to, when the click landed within reach
  /// of one. Null means the label goes on the sheet on its own, naming a net
  /// nothing is on yet — something is wired to it afterwards.
  pin: string | null;
  /// Where the text will be placed, when the click picked a spot away from the
  /// pin. Null means leave it where the sheet puts it.
  at: { x: number; y: number } | null;
  value: string;
  busy: boolean;
  /// Net names already on this sheet, offered for completion — labelling two
  /// pins with the same name is how they are joined, so the existing names are
  /// what the operator is usually reaching for.
  existingNets: string[];
  onChange: (value: string) => void;
  onApply: () => void;
  onCancel: () => void;
};

/// Names the net at the point the label tool was clicked.
///
/// The name is asked for in a modal rather than typed into the sheet: it is a
/// net name, the one piece of a schematic that has to be exact, and it is worth
/// being able to see the existing names while choosing it.
export function NetLabelModal(props: Props) {
  const uiText = useText();
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (props.open) {
      // Select the current name so re-labelling is a matter of typing over it.
      inputRef.current?.focus();
      inputRef.current?.select();
    }
  }, [props.open]);

  if (!props.open) {
    return null;
  }

  const trimmed = props.value.trim();
  const known = props.existingNets.includes(trimmed);

  return (
    <div className="overlay-backdrop" onClick={props.onCancel}>
      <div
        className="overlay-panel net-label-panel"
        role="dialog"
        aria-modal="true"
        aria-label={uiText('ネットラベル', 'Net label')}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="overlay-header">
          <h3>{uiText('ネットラベル', 'Net label')}</h3>
          <button type="button" className="overlay-close" onClick={props.onCancel} aria-label={uiText('閉じる', 'Close')}>
            ✕
          </button>
        </div>
        <form
          className="overlay-content net-label-form"
          onSubmit={(event) => {
            event.preventDefault();
            props.onApply();
          }}
        >
          <label className="net-label-field" htmlFor="net-label-name">
            <span>{uiText('ネット名', 'Net name')}</span>
            <input
              id="net-label-name"
              ref={inputRef}
              value={props.value}
              onChange={(event) => props.onChange(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Escape') {
                  event.preventDefault();
                  props.onCancel();
                }
              }}
              list="net-label-existing"
              placeholder={uiText('例: SWIO', 'e.g. SWIO')}
              autoComplete="off"
              spellCheck={false}
            />
            <datalist id="net-label-existing">
              {props.existingNets.map((net) => (
                <option key={net} value={net} />
              ))}
            </datalist>
          </label>

          <p className="net-label-target">
            {props.pin ? (
              <>{uiText('接続先ピン', 'Target pin')} <code>{props.pin}</code></>
            ) : (
              <>{uiText('単独配置（あとからワイヤツールで接続）', 'Place on the sheet, then connect it with the wire tool.')}</>
            )}
            {props.at ? (
              <>
                {' '}{uiText('／ 配置', '/ Position')} <code>{Math.round(props.at.x)}, {Math.round(props.at.y)}</code>
              </>
            ) : null}
          </p>
          <p className="net-label-hint">
            {trimmed === ''
              ? props.pin
                ? uiText('ネット名を空のまま適用すると、このピンのラベルを解除します。', 'Leave the name blank to remove the label from this pin.')
                : uiText('ネット名を入力してください。', 'Enter a net name.')
              : props.pin
                ? known
                  ? uiText(`既存のネット "${trimmed}" に接続します。`, `Connect to the existing net “${trimmed}”.`)
                  : uiText(`新しいネット "${trimmed}" を作成し、ラベルとして描画します。`, `Create the net “${trimmed}” and draw its label.`)
                : known
                  ? uiText(`既存のネット "${trimmed}" のラベルをシートに置きます。同名のラベルは同じネットです。`, `Place a label for “${trimmed}”. Labels with the same name share a net.`)
                  : uiText(`ラベル "${trimmed}" をシートに置きます。ピンや階層ラベルからワイヤでつなぐとネットになります。`, `Place the label “${trimmed}”. Wire it to a pin or hierarchical label to create the net.`)}
          </p>

          <div className="net-label-actions">
            <button type="button" onClick={props.onCancel}>
              {uiText('取消', 'Cancel')}
            </button>
            <button
              type="submit"
              className="net-label-apply"
              disabled={props.busy || (!props.pin && trimmed === '')}
            >
              {uiText('配置', 'Placement')}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
