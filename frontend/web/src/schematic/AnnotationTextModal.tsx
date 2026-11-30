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
        aria-label="テキスト"
        onClick={(event) => event.stopPropagation()}
      >
        <div className="overlay-header">
          <h3>{props.editing ? 'テキストを編集' : 'テキストを配置'}</h3>
          <button type="button" className="overlay-close" onClick={props.onCancel} aria-label="閉じる">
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
            <span>本文</span>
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
              placeholder="例: R7 は 5V 版のみ実装"
              spellCheck={false}
            />
          </label>

          {props.at ? (
            <p className="net-label-target">
              配置 <code>{Math.round(props.at.x)}, {Math.round(props.at.y)}</code>
            </p>
          ) : null}
          <p className="net-label-hint">
            回路には影響しません（ネットリストにも設計チェックにも現れません）。改行はそのまま描画されます。
          </p>

          <div className="net-label-actions">
            <button type="button" onClick={props.onCancel}>
              取消
            </button>
            <button type="submit" className="net-label-apply" disabled={props.value.trim() === ''}>
              {props.editing ? '更新' : '配置'}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
