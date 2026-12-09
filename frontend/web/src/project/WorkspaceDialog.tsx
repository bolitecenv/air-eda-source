import { useText } from '../common/language';
import { useLayoutEffect, useRef, type ReactNode } from 'react';
export function WorkspaceDialog({
  title,
  children,
  onClose,
  busy = false,
  wide = false,
  disableEscapeClose = false,
}: {
  title: string;
  children: ReactNode;
  onClose: () => void;
  busy?: boolean;
  /** For side-by-side content such as the plan picker. */
  wide?: boolean;
  /** Keep the dialog open on Escape (e.g. while capturing a key shortcut). */
  disableEscapeClose?: boolean;
}) {
  const uiText = useText();
  const ref = useRef<HTMLDialogElement>(null);
  const returnFocus = useRef(document.activeElement as HTMLElement | null);
  useLayoutEffect(() => {
    const dialog = ref.current!;
    const trigger = returnFocus.current;
    dialog.showModal();
    return () => {
      dialog.close();
      if (trigger?.isConnected) trigger.focus();
    };
  }, []);
  return (
    <dialog
      ref={ref}
      className={wide ? 'workspace-dialog workspace-dialog-wide' : 'workspace-dialog'}
      aria-label={title}
      onCancel={(event) => {
        event.preventDefault();
        if (!busy && !disableEscapeClose) onClose();
      }}
    >
      <header>
        <h2>{title}</h2>
        <button
          type="button"
          className="ws-icon-button"
          aria-label={uiText('閉じる', 'Close')}
          disabled={busy}
          onClick={onClose}
        >
          ×
        </button>
      </header>
      {children}
    </dialog>
  );
}
