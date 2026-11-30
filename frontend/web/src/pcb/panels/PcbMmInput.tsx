import { useEffect, useRef, useState } from 'react';

/** Canvas units per millimetre: the board model stores lengths in 1/10 mm. */
const UNITS_PER_MM = 10;

function unitsToMm(units: number): string {
  return String(Math.round((units / UNITS_PER_MM) * 1000) / 1000);
}

/**
 * Millimetre entry for a value the board stores in canvas units. The box keeps
 * raw text while it has focus, so it can be cleared and retyped; the number is
 * committed on blur or Enter, and Escape puts the previous one back.
 */
export function PcbMmInput({
  value, min = 0, max = Infinity, className, id, onCommit,
}: {
  /** Current value, in canvas units. */
  value: number;
  /** Smallest accepted value, in canvas units. */
  min?: number;
  /** Largest accepted value, in canvas units. */
  max?: number;
  className?: string;
  id?: string;
  onCommit: (units: number) => void;
}) {
  const [draft, setDraft] = useState(() => unitsToMm(value));
  const [editing, setEditing] = useState(false);
  const cancelledRef = useRef(false);

  // While the field is being edited its text is the source of truth; adopt the
  // incoming value again once focus leaves.
  useEffect(() => {
    if (!editing) setDraft(unitsToMm(value));
  }, [value, editing]);

  const commit = () => {
    setEditing(false);
    const mm = Number(draft.trim());
    if (draft.trim() === '' || !Number.isFinite(mm)) {
      setDraft(unitsToMm(value));
      return;
    }
    const units = Math.min(max, Math.max(min, Math.round(mm * UNITS_PER_MM * 1000) / 1000));
    setDraft(unitsToMm(units));
    if (units !== value) onCommit(units);
  };

  return (
    <input
      type="text"
      inputMode="decimal"
      id={id}
      className={className}
      value={draft}
      onFocus={() => setEditing(true)}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={() => {
        if (cancelledRef.current) {
          cancelledRef.current = false;
          setEditing(false);
          setDraft(unitsToMm(value));
          return;
        }
        commit();
      }}
      onKeyDown={(event) => {
        if (event.key === 'Enter') event.currentTarget.blur();
        if (event.key === 'Escape') {
          cancelledRef.current = true;
          event.currentTarget.blur();
        }
      }}
    />
  );
}
