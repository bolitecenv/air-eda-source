import { useText } from './language';
import { useEffect, useRef, type ReactNode } from 'react';

type Props = {
  title: string;
  onClose: () => void;
  children: ReactNode;
  /// Extra class on the panel, for sizing (e.g. the library browser's).
  className?: string;
  /// Controls shown in the header before the close button.
  headerActions?: ReactNode;
};

/// The app's dialog shell: a backdrop that closes on click, a titled panel,
/// and Escape to close. Callers render it only while it is open.
export function Modal({ title, onClose, children, className, headerActions }: Props) {
  const uiText = useText();
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === 'Escape') onCloseRef.current(); };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  return (
    <div className="overlay-backdrop" onClick={onClose}>
      <div
        className={`overlay-panel${className ? ` ${className}` : ''}`}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onClick={(event) => event.stopPropagation()}
      >
        <div className="overlay-header">
          <h3>{title}</h3>
          <div className="overlay-header-actions">
            {headerActions}
            <button type="button" className="overlay-close" onClick={onClose} aria-label={uiText('閉じる', 'Close')}>✕</button>
          </div>
        </div>
        {children}
      </div>
    </div>
  );
}
