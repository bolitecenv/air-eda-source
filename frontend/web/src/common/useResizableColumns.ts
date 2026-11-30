import { useEffect, useMemo, useState, type CSSProperties, type MouseEvent } from 'react';

export type ResizableColumn = { key: string; width: number; minWidth: number };

/// Column widths a user can drag, as a CSS grid template.
///
/// A drag is tracked on the window, not the handle: the pointer leaves a 4px
/// grab strip immediately, and the drag has to keep following it.
export function useResizableColumns(columns: readonly ResizableColumn[], templateVar: string) {
  const [widths, setWidths] = useState<Record<string, number>>(
    () => Object.fromEntries(columns.map((column) => [column.key, column.width])),
  );
  const [active, setActive] = useState<{ key: string; startX: number; startWidth: number } | null>(null);

  useEffect(() => {
    if (!active) return;
    const minWidth = columns.find((column) => column.key === active.key)?.minWidth ?? 40;
    const onMove = (event: globalThis.MouseEvent) => {
      const next = Math.max(minWidth, active.startWidth + event.clientX - active.startX);
      setWidths((previous) => ({ ...previous, [active.key]: next }));
    };
    const onUp = () => setActive(null);
    window.addEventListener('mousemove', onMove);
    window.addEventListener('mouseup', onUp);
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';
    return () => {
      window.removeEventListener('mousemove', onMove);
      window.removeEventListener('mouseup', onUp);
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
    };
  }, [active, columns]);

  const style = useMemo<CSSProperties>(() => ({
    [templateVar]: columns.map((column) => `${widths[column.key] ?? column.width}px`).join(' '),
  }) as CSSProperties, [columns, templateVar, widths]);

  function beginResize(event: MouseEvent<HTMLElement>, key: string) {
    event.preventDefault();
    event.stopPropagation();
    const column = columns.find((c) => c.key === key);
    setActive({ key, startX: event.clientX, startWidth: widths[key] ?? column?.width ?? 120 });
  }

  return { style, beginResize };
}
