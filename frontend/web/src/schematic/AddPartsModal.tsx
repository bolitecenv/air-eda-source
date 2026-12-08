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
    { key: 'reference', label: uiText('記号', 'Reference'), width: 72, minWidth: 56, cell: (row) => row.reference, className: 'library-browser-cell-strong' },
    { key: 'key', label: uiText('キー', 'Key'), width: 240, minWidth: 130, cell: (row) => row.key, className: 'library-browser-cell-data' },
    { key: 'name', label: uiText('名前', 'Name'), width: 220, minWidth: 140, cell: (row) => row.name },
    { key: 'library', label: uiText('分類', 'Category'), width: 160, minWidth: 100, cell: (row) => row.library, className: 'library-browser-cell-muted' },
    { key: 'footprint', label: uiText('フットプリント', 'Footprint'), width: 260, minWidth: 140, cell: (row) => row.footprint || uiText(`ピン ${row.pinCount}`, `${row.pinCount} pins`), className: 'library-browser-cell-muted' },
  ], [uiText]);
  const categories = useMemo(() => symbolBrowserCategories(props.symbolIndex), [props.symbolIndex]);
  const { onSearchSymbols } = props;
  const search = useMemo(
    () => async (query: string, limit: number) => (await onSearchSymbols(query, limit)).map(symbolCatalogEntry),
    [onSearchSymbols],
  );
  return (
    <LibraryBrowserModal
      open={props.open}
      title={uiText('部品を追加', 'Add parts')}
      noun={uiText('シンボル', 'Symbols')}
      categories={categories}
      loading={props.open && props.symbolIndex.length === 0}
      columns={columns}
      rowKey={(row) => row.key}
      rowText={rowText}
      search={search}
      searchPlaceholder={uiText('全ライブラリを検索（例: STM32 LQFP / 74HC / opamp）', 'Search all libraries (e.g. STM32 LQFP, 74HC, opamp)')}
      onPick={(row) => props.onPlaceSymbolGraphic(row.key)}
      onClose={props.onClose}
    />
  );
}
