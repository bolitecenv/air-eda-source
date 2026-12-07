import { useMemo } from 'react';
import { LibraryBrowserModal, type BrowserColumn } from '../common/LibraryBrowserModal';
import {
  symbolBrowserCategories,
  symbolCatalogEntry,
  type SymbolCatalogEntry,
  type SymbolIndexEntry,
} from '../common/libraryCatalog';

type Props = {
  open: boolean;
  symbolIndex: SymbolIndexEntry[];
  indexState: 'loading' | 'ready' | 'error';
  onSearchSymbols: (query: string, limit: number) => Promise<SymbolIndexEntry[]>;
  onClose: () => void;
  onPlaceSymbolGraphic: (symbolKey: string) => void;
};

const COLUMNS: BrowserColumn<SymbolCatalogEntry>[] = [
  { key: 'reference', label: '記号', width: 72, minWidth: 56, cell: (row) => row.reference, className: 'library-browser-cell-strong' },
  { key: 'key', label: 'キー', width: 240, minWidth: 130, cell: (row) => row.key, className: 'library-browser-cell-data' },
  { key: 'name', label: '名前', width: 220, minWidth: 140, cell: (row) => row.name },
  { key: 'library', label: '分類', width: 160, minWidth: 100, cell: (row) => row.library, className: 'library-browser-cell-muted' },
  { key: 'footprint', label: 'フットプリント', width: 260, minWidth: 140, cell: (row) => row.footprint || `ピン ${row.pinCount}`, className: 'library-browser-cell-muted' },
];

const rowText = (row: SymbolCatalogEntry) => `${row.key} ${row.name} ${row.reference} ${row.library} ${row.footprint ?? ''}`;

/// "Add parts": the shared library browser over the symbol index. Picking a
/// row puts that symbol in hand for placing on the sheet.
export function AddPartsModal(props: Props) {
  const categories = useMemo(() => {
    const byCategory = symbolBrowserCategories(props.symbolIndex);
    if (!byCategory.length) return [];
    // A family such as Device can contain symbols from several electrical categories.
    const families = new Map<string, SymbolCatalogEntry[]>();
    for (const category of byCategory) {
      for (const group of category.groups) {
        const family = families.get(group.label);
        if (family) family.push(...group.rows);
        else families.set(group.label, [...group.rows]);
      }
    }
    const groups = [...families].sort(([a], [b]) => a.localeCompare(b)).map(([label, rows]) => ({
      id: `lib:${label}`, label, rows: rows.sort((a, b) => a.name.localeCompare(b.name)),
    }));
    return [{ id: 'all', label: '全ライブラリ', count: props.symbolIndex.length, groups }, ...byCategory];
  }, [props.symbolIndex]);
  const { onSearchSymbols } = props;
  const search = useMemo(
    () => async (query: string, limit: number) => (await onSearchSymbols(query, limit)).map(symbolCatalogEntry),
    [onSearchSymbols],
  );
  return (
    <LibraryBrowserModal
      open={props.open}
      title="部品を追加"
      noun="シンボル"
      categories={categories}
      loading={props.indexState === 'loading' && props.symbolIndex.length === 0}
      loadError={props.indexState === 'error' ? '「部品を追加」を開き直してください' : null}
      columns={COLUMNS}
      rowKey={(row) => row.key}
      rowText={rowText}
      search={search}
      searchPlaceholder="全ライブラリを検索（例: STM32 LQFP / 74HC / opamp）"
      onPick={(row) => props.onPlaceSymbolGraphic(row.key)}
      onClose={props.onClose}
    />
  );
}
