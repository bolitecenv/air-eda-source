import { useText } from '../common/language';
import { useEffect, useRef } from 'react';

type Props = {
  open: boolean;
  /// Where the note will sit, so the operator can tell which click is being
  /// answered when two are placed in quick succession.
  at: { x: number; y: number } | null;
  /// Set when an existing note is being edited rather than a new one placed.
  editing: boolean;
  value: string;
  onChange: (value: string) => void;
  onApply: () => void;
  onCancel: () => void;
};

/// Writes a free note onto the sheet.
///
/// A textarea rather than a single-line input: notes on a schematic are usually
/// a sentence about a choice ("populate R7 only for 5 V"), and they read better
/// broken over two short lines than run off the edge of the drawing. Enter adds
/// a line; ⌘/Ctrl+Enter applies, which is what the button is for.
export function AnnotationTextModal(props: Props) {
  const uiText = useText();
  const inputRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    if (props.open) {
      inputRef.current?.focus();
      inputRef.current?.select();
    }
  }, [props.open]);

  if (!props.open) {
    return null;
  }

  return (
    <div className="overlay-backdrop" onClick={props.onCancel}>
      <div
        className="overlay-panel net-label-panel"
        role="dialog"
        aria-modal="true"
        aria-label={uiText('テキスト', 'Text')}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="overlay-header">
          <h3>{props.editing ? uiText('テキストを編集', 'Edit text') : uiText('テキストを配置', 'Place text')}</h3>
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
          <label className="net-label-field" htmlFor="schematic-annotation-text">
            <span>{uiText('本文', 'Text')}</span>
            <textarea
              id="schematic-annotation-text"
              ref={inputRef}
              className="schematic-annotation-textarea"
              value={props.value}
              rows={3}
              onChange={(event) => props.onChange(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Escape') {
                  event.preventDefault();
                  props.onCancel();
                  return;
                }
                if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
                  event.preventDefault();
                  props.onApply();
                }
              }}
              placeholder={uiText('例: R7 は 5V 版のみ実装', 'e.g. Fit R7 on the 5 V variant only')}
              spellCheck={false}
            />
          </label>

          {props.at ? (
            <p className="net-label-target">
              {uiText('配置', 'Placement')} <code>{Math.round(props.at.x)}, {Math.round(props.at.y)}</code>
            </p>
          ) : null}
          <p className="net-label-hint">
            {uiText('回路には影響しません（ネットリストにも設計チェックにも現れません）。改行はそのまま描画されます。', 'This is a drawing annotation. Line breaks are preserved.')}
          </p>

          <div className="net-label-actions">
            <button type="button" onClick={props.onCancel}>
              {uiText('取消', 'Cancel')}
            </button>
            <button type="submit" className="net-label-apply" disabled={props.value.trim() === ''}>
              {props.editing ? uiText('更新', 'Update') : uiText('配置', 'Placement')}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
