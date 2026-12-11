import { useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useText } from '../common/language';

type Props = {
  text?: string | null;
  label?: string;
};

type Pos = {
  left: number;
  top: number;
  above: boolean;
};

export function HelpTip({ text, label }: Props) {
  const uiText = useText();
  const triggerRef = useRef<HTMLSpanElement>(null);
  const [pos, setPos] = useState<Pos | null>(null);
  const trimmed = text?.trim();
  if (!trimmed) return null;
  const resolvedLabel = label ?? uiText('説明を表示', 'Show help');

  function openTip() {
    const el = triggerRef.current;
    if (!el || typeof window === 'undefined') return;
    const rect = el.getBoundingClientRect();
    const maxWidth = 280;
    const left = Math.max(8, Math.min(rect.left + rect.width / 2 - maxWidth / 2, window.innerWidth - maxWidth - 8));
    const above = rect.top > 120;
    const top = above ? rect.top - 6 : rect.bottom + 6;
    setPos({ left, top, above });
  }

  function closeTip() {
    setPos(null);
  }

  return (
    <>
      <span
        ref={triggerRef}
        className="pcb-help-tip"
        role="button"
        tabIndex={0}
        aria-label={resolvedLabel}
        onMouseEnter={openTip}
        onMouseLeave={closeTip}
        onFocus={openTip}
        onBlur={closeTip}
        onClick={(event) => event.stopPropagation()}
        onKeyDown={(event) => {
          if (event.key === 'Escape') {
            closeTip();
            event.stopPropagation();
          } else if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            event.stopPropagation();
            if (pos) closeTip();
            else openTip();
          }
        }}
      >
        ?
      </span>
      {pos && typeof document !== 'undefined'
        ? createPortal(
            <div
              className="pcb-help-popover project-light"
              role="tooltip"
              style={{
                left: `${pos.left}px`,
                top: `${pos.top}px`,
                transform: pos.above ? 'translateY(-100%)' : undefined,
              }}
            >
              {trimmed}
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
