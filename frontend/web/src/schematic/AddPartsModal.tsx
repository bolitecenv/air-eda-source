import { useText } from '../common/language';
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

const rowText = (row: SymbolCatalogEntry) => `${row.key} ${row.name} ${row.reference} ${row.library} ${row.footprint ?? ''}`;

/// "Add parts": the shared library browser over the symbol index. Picking a
/// row puts that symbol in hand for placing on the sheet.
export function AddPartsModal(props: Props) {
  const uiText = useText();
  const columns = useMemo<BrowserColumn<SymbolCatalogEntry>[]>(() => [
    { key: 'reference', label: uiText('ui.reference'), width: 72, minWidth: 56, cell: (row) => row.reference, className: 'library-browser-cell-strong' },
    { key: 'key', label: uiText('ui.key'), width: 240, minWidth: 130, cell: (row) => row.key, className: 'library-browser-cell-data' },
    { key: 'name', label: uiText('ui.name'), width: 220, minWidth: 140, cell: (row) => row.name },
    { key: 'library', label: uiText('ui.category'), width: 160, minWidth: 100, cell: (row) => row.library, className: 'library-browser-cell-muted' },
    { key: 'footprint', label: uiText('ui.footprint_3'), width: 260, minWidth: 140, cell: (row) => row.footprint || uiText('ui.0_pins', row.pinCount), className: 'library-browser-cell-muted' },
  ], [uiText]);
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
    return [{ id: 'all', label: uiText('ui.all_libraries'), count: props.symbolIndex.length, groups }, ...byCategory];
  }, [props.symbolIndex, uiText]);
  const { onSearchSymbols } = props;
  const search = useMemo(
    () => async (query: string, limit: number) => (await onSearchSymbols(query, limit)).map(symbolCatalogEntry),
    [onSearchSymbols],
  );
  return (
    <LibraryBrowserModal
      open={props.open}
      title={uiText('ui.add_parts')}
      noun={uiText('ui.symbols')}
      categories={categories}
      loading={props.indexState === 'loading' && props.symbolIndex.length === 0}
      loadError={props.indexState === 'error' ? uiText('ui.reopen_add_parts_to_try_again') : null}
      columns={columns}
      rowKey={(row) => row.key}
      rowText={rowText}
      search={search}
      searchPlaceholder={uiText('ui.search_all_libraries_e_g_stm32_lqfp')}
      onPick={(row) => props.onPlaceSymbolGraphic(row.key)}
      onClose={props.onClose}
    />
  );
}
