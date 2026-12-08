import { useText } from './language';
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Modal } from './Modal';
import { useResizableColumns } from './useResizableColumns';

/// A library shown as a tree: category, then group, then rows.
export type BrowserGroup<Row> = { id: string; label: string; rows: Row[] };
export type BrowserCategory<Row> = { id: string; label: string; count: number; groups: BrowserGroup<Row>[] };

export type BrowserColumn<Row> = {
  key: string;
  label: string;
  width: number;
  minWidth: number;
  cell: (row: Row) => ReactNode;
  className?: string;
};

/// How many search hits are worth showing. Past this the list stops being a
/// list; the dialog says so and the user narrows the query instead.
const SEARCH_LIMIT = 500;

type Props<Row> = {
  open: boolean;
  title: string;
  /// The thing being browsed, for empty and count messages ("シンボル").
  noun: string;
  categories: BrowserCategory<Row>[];
  /// Undefined while the library is still loading.
  loadError?: string | null;
  loading?: boolean;
  columns: BrowserColumn<Row>[];
  rowKey: (row: Row) => string;
  /// What the in-group filter matches against.
  rowText: (row: Row) => string;
  /// Search across the whole library, ignoring the selected category.
  search: (query: string, limit: number) => Promise<Row[]>;
  searchPlaceholder: string;
  /// Marks the row that is already open, if any.
  currentKey?: string | null;
  /// Extra controls in the header, e.g. "新規作成".
  headerActions?: ReactNode;
  onPick: (row: Row) => void;
  onClose: () => void;
};

/// The one library browser in the app. Two ways of finding an item, kept apart:
///
/// - **Browsing** — category, then group, then a filter over that group. All
///   local, so typing in the filter costs nothing.
/// - **Searching** — one box that looks across the whole library and ignores
///   the selected category. An item you can name is one you should not have to
///   navigate to.
///
/// The results show the search hits whenever the search box has text, and the
/// browsed group otherwise.
export function LibraryBrowserModal<Row>(props: Props<Row>) {
  const uiText = useText();
  const { open, categories, onClose } = props;
  const [categoryId, setCategoryId] = useState<string | null>(null);
  const [groupId, setGroupId] = useState<string | null>(null);
  const [filter, setFilter] = useState('');
  const [query, setQuery] = useState('');
  const [hits, setHits] = useState<{ rows: Row[]; truncated: boolean; pending: boolean }>({ rows: [], truncated: false, pending: false });
  const searchRef = useRef<HTMLInputElement | null>(null);
  const requestRef = useRef(0);
  const { style, beginResize } = useResizableColumns(props.columns, '--library-browser-grid');

  // Keep the selection on something that exists: the tree arrives after the
  // dialog can open, and changes as the library changes.
  useEffect(() => {
    const category = categories.find((c) => c.id === categoryId) ?? categories[0] ?? null;
    if (!category) return;
    if (category.id !== categoryId) setCategoryId(category.id);
    if (!category.groups.some((g) => g.id === groupId)) setGroupId(category.groups[0]?.id ?? null);
  }, [categories, categoryId, groupId]);

  useEffect(() => {
    if (open) searchRef.current?.focus();
  }, [open]);

  const searchActive = query.trim().length > 0;
  const { search } = props;
  useEffect(() => {
    const q = query.trim();
    if (!q) {
      setHits({ rows: [], truncated: false, pending: false });
      return;
    }
    const request = ++requestRef.current;
    setHits((previous) => ({ ...previous, pending: true }));
    const timer = window.setTimeout(() => {
      void search(q, SEARCH_LIMIT + 1).then((rows) => {
        // A slower earlier search must not overwrite a newer answer.
        if (requestRef.current !== request) return;
        setHits({ rows: rows.slice(0, SEARCH_LIMIT), truncated: rows.length > SEARCH_LIMIT, pending: false });
      });
    }, 200);
    return () => window.clearTimeout(timer);
  }, [query, search]);

  const category = categories.find((c) => c.id === categoryId) ?? null;
  const group = category?.groups.find((g) => g.id === groupId) ?? null;
  const { rowText } = props;
  const browsed = useMemo(() => {
    const rows = group?.rows ?? [];
    const q = filter.trim().toLowerCase();
    return q ? rows.filter((row) => rowText(row).toLowerCase().includes(q)) : rows;
  }, [filter, group, rowText]);

  if (!open) return null;

  const rows = searchActive ? hits.rows : browsed;
  const countLabel = searchActive
    ? hits.pending ? uiText('検索中…', 'Searching…') : `${hits.rows.length}${hits.truncated ? '+' : ''} ${uiText('件 · 全ライブラリ', 'results · All libraries')}`
    : `${browsed.length} / ${group?.rows.length ?? 0} ${uiText('件', 'results')}`;

  return (
    <Modal title={props.title} onClose={onClose} className="library-browser-panel" headerActions={props.headerActions}>
        <div className="overlay-content library-browser-content">
          <div className="library-browser-search">
            <input
              ref={searchRef}
              id="library-global-search"
              type="search"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={props.searchPlaceholder}
              aria-label={uiText(`${props.noun}を全ライブラリから検索`, `Search all libraries: ${props.noun}`)}
            />
            {searchActive ? (
              <button type="button" className="library-browser-clear" onClick={() => setQuery('')}>{uiText('クリア', 'Clear')}</button>
            ) : null}
          </div>

          {props.loading ? (
            <p className="library-browser-empty">{uiText(`${props.noun}ライブラリを読み込み中…`, 'Loading library…')}</p>
          ) : props.loadError ? (
            <p className="library-browser-empty">{uiText(`${props.noun}ライブラリを読み込めませんでした（${props.loadError}）。`, `Could not load library: ${props.loadError}`)}</p>
          ) : categories.length === 0 && !searchActive ? (
            <p className="library-browser-empty">{uiText(`${props.noun}ライブラリが空です。`, 'Library is empty.')}</p>
          ) : (
            <div className="library-browser-layout">
              <nav className={`library-browser-pane${searchActive ? ' library-browser-pane-dimmed' : ''}`} aria-label={uiText('分類', 'Category')}>
                <p className="library-browser-pane-title">{uiText('分類', 'Category')}</p>
                <div className="library-browser-nav">
                  {categories.map((c) => (
                    <button
                      key={c.id}
                      type="button"
                      className={`library-browser-nav-button${c.id === categoryId ? ' library-browser-nav-active' : ''}`}
                      aria-current={c.id === categoryId ? 'true' : undefined}
                      onClick={() => { setCategoryId(c.id); setGroupId(c.groups[0]?.id ?? null); setFilter(''); }}
                    >
                      <span>{c.label}</span>
                      <span className="library-browser-count">{c.count}</span>
                    </button>
                  ))}
                </div>
              </nav>

              <nav className={`library-browser-pane${searchActive ? ' library-browser-pane-dimmed' : ''}`} aria-label={uiText('ライブラリ', 'Library')}>
                <p className="library-browser-pane-title">{uiText('ライブラリ', 'Library')}</p>
                <div className="library-browser-nav">
                  {(category?.groups ?? []).map((g) => (
                    <button
                      key={g.id}
                      type="button"
                      className={`library-browser-nav-button${g.id === groupId ? ' library-browser-nav-active' : ''}`}
                      aria-current={g.id === groupId ? 'true' : undefined}
                      onClick={() => { setGroupId(g.id); setFilter(''); }}
                    >
                      <span>{g.label}</span>
                      <span className="library-browser-count">{g.rows.length}</span>
                    </button>
                  ))}
                </div>
              </nav>

              <section className="library-browser-pane library-browser-results">
                {searchActive ? (
                  <p className="library-browser-hint">
                    {uiText('全ライブラリを検索中（分類の選択は使われません）。', 'Searching all libraries.')}
                    {hits.truncated ? uiText(`先頭 ${SEARCH_LIMIT} 件のみ表示。絞り込んでください。`, `Showing the first ${SEARCH_LIMIT} hits. Refine your search.`) : ''}
                  </p>
                ) : (
                  <input
                    id="library-search"
                    className="library-browser-filter"
                    type="search"
                    value={filter}
                    onChange={(event) => setFilter(event.target.value)}
                    placeholder={uiText(`${group?.label ?? ''} の中を絞り込み`, `Filter ${group?.label ?? ''}`)}
                    aria-label={uiText('選択中のライブラリ内を絞り込み', 'Filter the selected library')}
                  />
                )}
                <p className="library-browser-count-line">{countLabel}</p>

                {rows.length === 0 ? (
                  <p className="library-browser-empty">
                    {searchActive ? (hits.pending ? '' : uiText(`該当する${props.noun}がありません。検索語を変えてください。`, 'No matches. Try another search.')) : uiText('該当する項目がありません。', 'No matching items.')}
                  </p>
                ) : (
                  <div className="library-browser-list" role="list" aria-label={uiText(`${props.noun}一覧`, `${props.noun} list`)} style={style}>
                    <div className="library-browser-list-header">
                      {props.columns.map((column, index) => (
                        <span key={column.key} className="library-browser-header-cell">
                          {column.label}
                          {index < props.columns.length - 1 ? (
                            <button
                              type="button"
                              className="library-browser-resizer"
                              aria-label={uiText(`${column.label} 列の幅を変える`, `Resize ${column.label} column`)}
                              onMouseDown={(event) => beginResize(event, column.key)}
                            />
                          ) : null}
                        </span>
                      ))}
                    </div>
                    {rows.map((row) => {
                      const key = props.rowKey(row);
                      return (
                        <button
                          key={key}
                          type="button"
                          role="listitem"
                          className={`library-browser-row${key === props.currentKey ? ' library-browser-row-current' : ''}`}
                          onClick={() => props.onPick(row)}
                        >
                          {props.columns.map((column) => (
                            <span key={column.key} className={column.className}>{column.cell(row)}</span>
                          ))}
                        </button>
                      );
                    })}
                  </div>
                )}
              </section>
            </div>
          )}
        </div>
    </Modal>
  );
}
