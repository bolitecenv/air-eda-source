import { useText } from '../common/language';
import { useLabel } from '../common/labels';
import {
  FIELD_LABEL,
  FIELD_ORDER,
  ISSUE_TEXT,
  ITEM_NOUN,
  LENGTH_FIELDS,
  PAD_SHAPES,
  PIN_ORIENTATIONS,
  PIN_TYPES,
  trimNumber,
  unitScale,
  type LibraryKind,
} from './libraryEditorConfig';
import type { ReactNode } from 'react';
import type { EditorIssue, LibraryItem } from './useLibraryDraft';

type Props = {
  kind: LibraryKind;
  item: LibraryItem | null;
  selectedCount: number;
  issues: EditorIssue[];
  onField: (field: string, value: string) => void;
  onDelete: () => void;
  onRotate: () => void;
  onSelect: (id: string) => void;
  onError: (message: string) => void;
  /// Sections after the item and the check (the grid settings).
  children?: ReactNode;
};

/// The selected item's fields (lengths in mm) and the library check.
export function PropertiesPanel({ kind, item, selectedCount, issues, onField, onDelete, onRotate, onSelect, onError, children }: Props) {
  const labelText = useLabel();
  const t = useText();
  function lookup(keys: Map<string, string>, id: string, fallback = id) {
    const key = keys.get(id);
    return key ? t(key) : fallback;
  }
  function commit(field: string, raw: string) {
    if (!item) return;
    const current = item[field];
    let value = raw;
    if (typeof current === 'number' && LENGTH_FIELDS.has(field)) {
      const parsed = Number(raw);
      if (!Number.isFinite(parsed)) {
        onError(t('library.numeric', lookup(FIELD_LABEL, field)));
        return;
      }
      value = String(parsed * unitScale(kind));
    }
    if (String(current) !== value) onField(field, value);
  }

  function control(field: string) {
    if (!item) return null;
    const current = item[field];
    const key = `${item.id}-${field}-${String(current)}`;
    if (field === 'type' && item.kind === 'pin') {
      const known = PIN_TYPES.some(([v]) => v === current);
      return (
        <select key={key} defaultValue={String(current)} onChange={(e) => commit(field, e.target.value)}>
          {known ? null : <option value={String(current)}>{String(current)}</option>}
          {PIN_TYPES.map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
        </select>
      );
    }
    if (field === 'shape' && item.kind === 'pad') {
      const known = PAD_SHAPES.some(([v]) => v === current);
      return (
        <select key={key} defaultValue={String(current)} onChange={(e) => commit(field, e.target.value)}>
          {known ? null : <option value={String(current)}>{String(current)}</option>}
          {PAD_SHAPES.map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
        </select>
      );
    }
    if (field === 'angle' && item.kind === 'pin') {
      const known = PIN_ORIENTATIONS.some(([v]) => Number(v) === Number(current));
      return (
        <select key={key} defaultValue={known ? String(Number(current)) : String(current)} onChange={(e) => commit(field, e.target.value)}>
          {known ? null : <option value={String(current)}>{String(current)}°</option>}
          {PIN_ORIENTATIONS.map(([value, label]) => <option key={value} value={value}>{t(label)}</option>)}
        </select>
      );
    }
    if (field === 'side') {
      return (
        <select key={key} defaultValue={String(current)} onChange={(e) => commit(field, e.target.value)}>
          <option value="front">{labelText('front')}</option>
          <option value="back">{labelText('back')}</option>
        </select>
      );
    }
    const isLength = typeof current === 'number' && LENGTH_FIELDS.has(field);
    const shown = isLength ? trimNumber((current as number) / unitScale(kind)) : String(current);
    return (
      <span className="libed-field-input">
        <input
          key={key}
          defaultValue={shown}
          inputMode={typeof current === 'number' ? 'decimal' : undefined}
          spellCheck={false}
          onBlur={(e) => commit(field, e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') e.currentTarget.blur();
            if (e.key === 'Escape') { e.currentTarget.value = shown; e.currentTarget.blur(); }
          }}
        />
        {isLength ? <span className="libed-unit">mm</span> : null}
      </span>
    );
  }

  const fields = item ? FIELD_ORDER.filter((f) => typeof item[f] === 'string' || typeof item[f] === 'number') : [];
  // A footprint's silk width is a stroke, not a size.
  const shownFields = item?.kind === 'polyline' ? fields.filter((f) => f === 'side') : fields;
  const noun = item ? lookup(ITEM_NOUN, item.kind) : '';

  return (
    <aside className="libed-props" aria-label={labelText('properties')}>
      {item ? (
        <section className="libed-props-section">
          <h4>
            {noun}
            {typeof item.number === 'string' && item.number ? <span className="libed-props-number">{item.number}</span> : null}
            {selectedCount > 1 ? <span className="libed-muted"> {labelText('more')} {selectedCount - 1}</span> : null}
          </h4>
          <form className="libed-fields" onSubmit={(e) => e.preventDefault()}>
            {shownFields.map((field) => (
              <label key={field} className="libed-field">
                <span>{lookup(FIELD_LABEL, field)}</span>
                {control(field)}
              </label>
            ))}
            {item.kind === 'polyline' && Array.isArray(item.points) ? (
              <p className="libed-muted">{(item.points as unknown[]).length} {labelText('pointsMoveOrRotateThe')}</p>
            ) : null}
          </form>
          <div className="libed-props-actions">
            <button type="button" className="libed-bar-button" onClick={onRotate}>{labelText('rotate')}<kbd>R</kbd></button>
            <button type="button" className="libed-delete" onClick={onDelete}>{labelText('delete')}<kbd>Del</kbd></button>
          </div>
        </section>
      ) : (
        <section className="libed-props-section">
          <h4>{labelText('noSelection')}</h4>
          <p className="libed-muted">{labelText('clickAnItemWithThe')}</p>
        </section>
      )}
      <section className="libed-props-section">
        <h4>{labelText('check')}</h4>
        {issues.length === 0 ? <p className="libed-ok">{labelText('noIssuesFound')}</p> : (
          <ul className="libed-issues">
            {issues.map((issue, index) => (
              <li key={`${issue.code}-${index}`}>
                <button type="button" disabled={!issue.item_id} onClick={() => issue.item_id && onSelect(issue.item_id)}>
                  {lookup(ISSUE_TEXT, issue.code, issue.message)}
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
      {children}
    </aside>
  );
}
