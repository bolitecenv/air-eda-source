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
  function commit(field: string, raw: string) {
    if (!item) return;
    const current = item[field];
    let value = raw;
    if (typeof current === 'number' && LENGTH_FIELDS.has(field)) {
      const parsed = Number(raw);
      if (!Number.isFinite(parsed)) {
        onError(`${FIELD_LABEL[field]} には数値を入れてください`);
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
          {PIN_TYPES.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
        </select>
      );
    }
    if (field === 'shape' && item.kind === 'pad') {
      const known = PAD_SHAPES.some(([v]) => v === current);
      return (
        <select key={key} defaultValue={String(current)} onChange={(e) => commit(field, e.target.value)}>
          {known ? null : <option value={String(current)}>{String(current)}</option>}
          {PAD_SHAPES.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
        </select>
      );
    }
    if (field === 'angle' && item.kind === 'pin') {
      const known = PIN_ORIENTATIONS.some(([v]) => Number(v) === Number(current));
      return (
        <select key={key} defaultValue={known ? String(Number(current)) : String(current)} onChange={(e) => commit(field, e.target.value)}>
          {known ? null : <option value={String(current)}>{String(current)}°</option>}
          {PIN_ORIENTATIONS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
        </select>
      );
    }
    if (field === 'side') {
      return (
        <select key={key} defaultValue={String(current)} onChange={(e) => commit(field, e.target.value)}>
          <option value="front">表</option>
          <option value="back">裏</option>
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
  const noun = item ? ITEM_NOUN[item.kind] ?? item.kind : '';

  return (
    <aside className="libed-props" aria-label="プロパティ">
      {item ? (
        <section className="libed-props-section">
          <h4>
            {noun}
            {typeof item.number === 'string' && item.number ? <span className="libed-props-number">{item.number}</span> : null}
            {selectedCount > 1 ? <span className="libed-muted"> ほか {selectedCount - 1}</span> : null}
          </h4>
          <form className="libed-fields" onSubmit={(e) => e.preventDefault()}>
            {shownFields.map((field) => (
              <label key={field} className="libed-field">
                <span>{FIELD_LABEL[field] ?? field}</span>
                {control(field)}
              </label>
            ))}
            {item.kind === 'polyline' && Array.isArray(item.points) ? (
              <p className="libed-muted">{(item.points as unknown[]).length} 点の線。形は移動・回転で、頂点はやり直して描きます。</p>
            ) : null}
          </form>
          <div className="libed-props-actions">
            <button type="button" className="libed-bar-button" onClick={onRotate}>回転<kbd>R</kbd></button>
            <button type="button" className="libed-delete" onClick={onDelete}>削除<kbd>Del</kbd></button>
          </div>
        </section>
      ) : (
        <section className="libed-props-section">
          <h4>選択なし</h4>
          <p className="libed-muted">選択ツール（V）で項目をクリックすると、ここで番号・名前・寸法を編集できます。</p>
        </section>
      )}
      <section className="libed-props-section">
        <h4>チェック</h4>
        {issues.length === 0 ? <p className="libed-ok">問題はありません。</p> : (
          <ul className="libed-issues">
            {issues.map((issue, index) => (
              <li key={`${issue.code}-${index}`}>
                <button type="button" disabled={!issue.item_id} onClick={() => issue.item_id && onSelect(issue.item_id)}>
                  {ISSUE_TEXT[issue.code] ?? issue.message}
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
