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
        aria-label={uiText('ui.net_label')}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="overlay-header">
          <h3>{uiText('ui.net_label')}</h3>
          <button type="button" className="overlay-close" onClick={props.onCancel} aria-label={uiText('ui.close')}>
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
            <span>{uiText('ui.net_name')}</span>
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
              placeholder={uiText('ui.e_g_swio')}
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
              <>{uiText('ui.target_pin')} <code>{props.pin}</code></>
            ) : (
              <>{uiText('ui.place_on_the_sheet_then_connect_it')}</>
            )}
            {props.at ? (
              <>
                {' '}{uiText('ui.position_2')} <code>{Math.round(props.at.x)}, {Math.round(props.at.y)}</code>
              </>
            ) : null}
          </p>
          <p className="net-label-hint">
            {trimmed === ''
              ? props.pin
                ? uiText('ui.leave_the_name_blank_to_remove_the')
                : uiText('ui.enter_a_net_name')
              : props.pin
                ? known
                  ? uiText('ui.connect_to_the_existing_net_0', trimmed)
                  : uiText('ui.create_the_net_0_and_draw_its', trimmed)
                : known
                  ? uiText('ui.place_a_label_for_0_labels_with', trimmed)
                  : uiText('ui.place_the_label_0_wire_it_to', trimmed)}
          </p>

          <div className="net-label-actions">
            <button type="button" onClick={props.onCancel}>
              {uiText('ui.cancel_2')}
            </button>
            <button
              type="submit"
              className="net-label-apply"
              disabled={props.busy || (!props.pin && trimmed === '')}
            >
              {uiText('ui.placement')}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
