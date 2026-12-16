import { useLabel } from '../common/labels';
import { useEffect, useMemo, useState, type MouseEvent } from 'react';
import { LibraryBrowserModal, type BrowserColumn } from '../common/LibraryBrowserModal';
import {
  loadFootprintIndex,
  symbolBrowserCategories,
  symbolCatalogEntry,
  type FootprintEntry,
  type SymbolCatalogEntry,
  type SymbolIndexEntry,
} from '../common/libraryCatalog';
import { useText } from '../common/language';
import { Modal } from '../common/Modal';

type SymbolFootprintRow = {
  componentId: string;
  symbol: string;
  refdes: string;
  footprint: string;
};

type SymbolGroup = {
  symbol: string;
  componentIds: string[];
  unassigned: number;
};

type Props = {
  open: boolean;
  busy: boolean;
  symbolFootprintRows: SymbolFootprintRow[];
  visibleSymbolFootprintRows: SymbolFootprintRow[];
  showOnlyUnassigned: boolean;
  unassignedCount: number;
  symbolGroups: SymbolGroup[];
  bulkSymbol: string;
  bulkFootprint: string;
  pendingFootprints: Record<string, string>;
  pendingSymbols: Record<string, string>;
  availableFootprints: string[];
  availableSymbols: string[];
  symbolIndex?: SymbolIndexEntry[];
  symbolIndexState?: 'loading' | 'ready' | 'error';
  onClose: () => void;
  onSetShowOnlyUnassigned: (value: boolean) => void;
  onSetBulkSymbol: (value: string) => void;
  onSetBulkFootprint: (value: string) => void;
  onSearchKicadFootprints: (query: string) => void;
  onSearchSymbols?: (query: string, limit: number) => Promise<SymbolIndexEntry[]>;
  onUpdatePendingSymbol: (componentId: string, value: string) => void;
  onUpdatePendingFootprint: (componentId: string, value: string) => void;
  onApplyBulkFootprint: (symbol: string, footprint: string) => void;
  onApply: () => void;
};

const UNASSIGNED = 'UNKNOWN_FOOTPRINT';
const MAX_VISIBLE_FOOTPRINTS = 400;

function extractLibraryName(ref: string): string | null {
  const colon = ref.indexOf(':');
  return colon > 0 ? ref.slice(0, colon) : null;
}

export function FootprintMapModal(props: Props) {
  const labelText = useLabel();
  const uiText = useText();
  const [componentQuery, setComponentQuery] = useState('');
  const [libraryFilter, setLibraryFilter] = useState('');
  const [footprintQuery, setFootprintQuery] = useState('');
  const [selectedLibrary, setSelectedLibrary] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [anchorId, setAnchorId] = useState<string | null>(null);
  const [footprintIndex, setFootprintIndex] = useState<FootprintEntry[]>([]);
  const [indexLoading, setIndexLoading] = useState(false);
  const [indexError, setIndexError] = useState<string | null>(null);
  const [symbolPickerTargetId, setSymbolPickerTargetId] = useState<string | null>(null);

  useEffect(() => {
    if (!props.open) return;
    let cancelled = false;
    setIndexLoading(true);
    setIndexError(null);
    void loadFootprintIndex()
      .then((entries) => {
        if (!cancelled) {
          setFootprintIndex(entries);
          setIndexLoading(false);
        }
      })
      .catch((error) => {
        if (!cancelled) {
          setIndexError((error as Error).message);
          setIndexLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [props.open]);

  const effectiveRowState = useMemo(() => {
    return props.symbolFootprintRows.map((row) => {
      const hasPendingFp = row.componentId in props.pendingFootprints;
      const hasPendingSym = row.componentId in props.pendingSymbols;
      const currentFp = hasPendingFp
        ? props.pendingFootprints[row.componentId]
        : row.footprint === UNASSIGNED
          ? ''
          : row.footprint;
      const currentSym = hasPendingSym ? props.pendingSymbols[row.componentId] : row.symbol;
      const fpChanged = currentFp.trim() !== '' && currentFp.trim() !== row.footprint;
      const symChanged = currentSym.trim() !== '' && currentSym.trim() !== row.symbol;
      const isMissing = currentFp.trim() === '' || (row.footprint === UNASSIGNED && !fpChanged);
      const isChanged = fpChanged || symChanged;
      return { row, currentFp, currentSym, fpChanged, symChanged, isMissing, isChanged };
    });
  }, [props.symbolFootprintRows, props.pendingFootprints, props.pendingSymbols]);

  const stateById = useMemo(
    () => new Map(effectiveRowState.map((item) => [item.row.componentId, item])),
    [effectiveRowState],
  );

  const visibleComponentItems = useMemo(() => {
    const needle = componentQuery.trim().toLowerCase();
    return props.visibleSymbolFootprintRows
      .map((row) => stateById.get(row.componentId)!)
      .filter((item) => {
        if (!needle) return true;
        return (
          item.row.refdes.toLowerCase().includes(needle)
          || item.row.symbol.toLowerCase().includes(needle)
          || item.row.footprint.toLowerCase().includes(needle)
          || item.currentSym.toLowerCase().includes(needle)
          || item.currentFp.toLowerCase().includes(needle)
        );
      });
  }, [props.visibleSymbolFootprintRows, stateById, componentQuery]);

  // Reset transient filters and pick an intuitive initial target when opening.
  useEffect(() => {
    if (!props.open) return;
    setComponentQuery('');
    setLibraryFilter('');
    setFootprintQuery('');
    setSymbolPickerTargetId(null);

    const firstMissing = props.symbolFootprintRows.find((r) => r.footprint === UNASSIGNED);
    const initial = firstMissing ?? props.symbolFootprintRows[0] ?? null;
    if (initial) {
      setSelectedIds([initial.componentId]);
      setAnchorId(initial.componentId);
      setSelectedLibrary(extractLibraryName(initial.footprint === UNASSIGNED ? '' : initial.footprint));
    } else {
      setSelectedIds([]);
      setAnchorId(null);
      setSelectedLibrary(null);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.open]);

  const footprintLibraries = useMemo(() => {
    const counts = new Map<string, number>();
    for (const entry of footprintIndex) {
      counts.set(entry.library, (counts.get(entry.library) ?? 0) + 1);
    }
    const filter = libraryFilter.trim().toLowerCase();
    return Array.from(counts.entries())
      .map(([name, count]) => ({ name, count }))
      .filter((lib) => !filter || lib.name.toLowerCase().includes(filter))
      .sort((a, b) => a.name.localeCompare(b.name));
  }, [footprintIndex, libraryFilter]);

  const filteredFootprints = useMemo(() => {
    const needle = footprintQuery.trim().toLowerCase();
    if (needle) {
      const terms = needle.split(/\s+/).filter(Boolean);
      return footprintIndex.filter((entry) => {
        const hay = entry.ref.toLowerCase();
        return terms.every((term) => hay.includes(term));
      });
    }
    if (selectedLibrary) {
      return footprintIndex.filter((entry) => entry.library === selectedLibrary);
    }
    return footprintIndex;
  }, [footprintIndex, footprintQuery, selectedLibrary]);

  const visibleFootprints = useMemo(
    () => filteredFootprints.slice(0, MAX_VISIBLE_FOOTPRINTS),
    [filteredFootprints],
  );

  const selectedSet = useMemo(() => new Set(selectedIds), [selectedIds]);
  const activeSelectedItems = useMemo(
    () => selectedIds.map((id) => stateById.get(id)).filter((item): item is NonNullable<typeof item> => Boolean(item)),
    [selectedIds, stateById],
  );
  const primaryItem = activeSelectedItems[0] ?? null;

  const changedCount = useMemo(
    () => effectiveRowState.filter((item) => item.isChanged).length,
    [effectiveRowState],
  );
  const remainingUnassignedCount = useMemo(
    () => effectiveRowState.filter((item) => item.isMissing).length,
    [effectiveRowState],
  );

  const symbolColumns = useMemo<BrowserColumn<SymbolCatalogEntry>[]>(() => [
    { key: 'reference', label: uiText('記号', 'Ref'), width: 72, minWidth: 56, cell: (row) => row.reference, className: 'library-browser-cell-strong' },
    { key: 'key', label: uiText('キー', 'Key'), width: 240, minWidth: 130, cell: (row) => row.key, className: 'library-browser-cell-data' },
    { key: 'name', label: uiText('名前', 'Name'), width: 220, minWidth: 140, cell: (row) => row.name },
    { key: 'library', label: uiText('分類', 'Category'), width: 160, minWidth: 100, cell: (row) => row.library, className: 'library-browser-cell-muted' },
    { key: 'footprint', label: uiText('推奨フットプリント', 'Default footprint'), width: 240, minWidth: 140, cell: (row) => row.footprint || '—', className: 'library-browser-cell-muted' },
  ], [uiText]);

  const symbolCategories = useMemo(() => {
    const byCategory = symbolBrowserCategories(props.symbolIndex ?? []);
    if (!byCategory.length) return [];
    const families = new Map<string, SymbolCatalogEntry[]>();
    for (const category of byCategory) {
      for (const group of category.groups) {
        const family = families.get(group.label);
        if (family) family.push(...group.rows);
        else families.set(group.label, [...group.rows]);
      }
    }
    const groups = [...families]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([label, rows]) => ({
        id: `lib:${label}`,
        label,
        rows: rows.sort((a, b) => a.name.localeCompare(b.name)),
      }));
    return [{ id: 'all', label: uiText('全ライブラリ', 'All libraries'), count: props.symbolIndex?.length ?? 0, groups }, ...byCategory];
  }, [props.symbolIndex, uiText]);

  const searchSymbolsFn = useMemo(
    () => async (q: string, limit: number) => {
      if (props.onSearchSymbols) {
        return (await props.onSearchSymbols(q, limit)).map(symbolCatalogEntry);
      }
      const lower = q.toLowerCase();
      return (props.symbolIndex ?? [])
        .filter((e) => e.key.toLowerCase().includes(lower) || (e.name ?? '').toLowerCase().includes(lower))
        .slice(0, limit)
        .map(symbolCatalogEntry);
    },
    [props.onSearchSymbols, props.symbolIndex],
  );

  if (!props.open) {
    return null;
  }

  const totalCount = props.symbolFootprintRows.length;
  const assignedCount = totalCount - remainingUnassignedCount;

  function handleSelectComponent(componentId: string, event: MouseEvent<HTMLButtonElement>) {
    if (event.shiftKey && anchorId) {
      const ids = visibleComponentItems.map((item) => item.row.componentId);
      const start = ids.indexOf(anchorId);
      const end = ids.indexOf(componentId);
      if (start >= 0 && end >= 0) {
        const [lo, hi] = start <= end ? [start, end] : [end, start];
        setSelectedIds(ids.slice(lo, hi + 1));
        return;
      }
    }
    if (event.metaKey || event.ctrlKey) {
      setSelectedIds((prev) => (prev.includes(componentId) ? prev.filter((id) => id !== componentId) : [...prev, componentId]));
      setAnchorId(componentId);
      return;
    }
    setSelectedIds([componentId]);
    setAnchorId(componentId);
    const item = stateById.get(componentId);
    const lib = item ? extractLibraryName(item.currentFp) : null;
    if (lib && footprintIndex.some((e) => e.library === lib)) {
      setSelectedLibrary(lib);
    }
  }

  function handleSelectSameSymbol() {
    if (!primaryItem) return;
    const targetSym = primaryItem.currentSym;
    const matchingIds = props.symbolFootprintRows
      .filter((row) => (stateById.get(row.componentId)?.currentSym ?? row.symbol) === targetSym)
      .map((row) => row.componentId);
    if (matchingIds.length > 0) {
      setSelectedIds(matchingIds);
      setAnchorId(matchingIds[0]);
    }
  }

  function assignFootprintToSelection(footprintRef: string) {
    if (selectedIds.length === 0) return;
    for (const id of selectedIds) {
      props.onUpdatePendingFootprint(id, footprintRef);
    }
    // In single-part mode, automatically advance to the next visible unassigned part like KiCad CvPcb.
    if (selectedIds.length === 1) {
      const idx = visibleComponentItems.findIndex((item) => item.row.componentId === selectedIds[0]);
      if (idx >= 0) {
        const nextUnassigned = visibleComponentItems.slice(idx + 1).find((item) => item.isMissing);
        if (nextUnassigned) {
          setSelectedIds([nextUnassigned.row.componentId]);
          setAnchorId(nextUnassigned.row.componentId);
        }
      }
    }
  }

  const sameSymbolCount = primaryItem
    ? props.symbolFootprintRows.filter((row) => (stateById.get(row.componentId)?.currentSym ?? row.symbol) === primaryItem.currentSym).length
    : 0;

  const isGlobalFootprintSearch = footprintQuery.trim().length > 0;
  const activeSymbolTarget = symbolPickerTargetId ? stateById.get(symbolPickerTargetId) ?? null : null;

  return (
    <>
      <Modal
        title={uiText('シンボル / フットプリント割当', 'Symbol / Footprint Assignment')}
        onClose={() => {
          if (symbolPickerTargetId !== null) return;
          props.onClose();
        }}
        className="schematic-fp-dialog project-light"
      >
        {totalCount === 0 ? (
          <div className="overlay-content">
            <p className="empty-state">{uiText('コンポーネントがありません', 'No components on this sheet')}</p>
          </div>
        ) : (
          <>
            <div className="schematic-fp-summary">
              <div className="schematic-fp-summary-left">
                <span className="schematic-fp-summary-main">
                  {uiText(`割当済み ${assignedCount} / ${totalCount} 部品`, `${assignedCount} / ${totalCount} parts assigned`)}
                </span>
                {remainingUnassignedCount > 0 ? (
                  <span className="schematic-fp-pill is-warning">
                    {uiText(`未割当 ${remainingUnassignedCount}件`, `${remainingUnassignedCount} unassigned`)}
                  </span>
                ) : (
                  <span className="schematic-fp-pill is-ok">
                    {uiText('すべて割当済み', 'All assigned')}
                  </span>
                )}
                {changedCount > 0 ? (
                  <span className="schematic-fp-pill is-changed">
                    {uiText(`変更 ${changedCount}件`, `${changedCount} changed`)}
                  </span>
                ) : null}
              </div>

              <div className="schematic-fp-summary-right">
                {primaryItem ? (
                  <>
                    <span className="schematic-fp-selection-hint">
                      {activeSelectedItems.length === 1
                        ? uiText(`選択中: ${primaryItem.row.refdes}`, `Selected: ${primaryItem.row.refdes}`)
                        : uiText(`${activeSelectedItems.length} 部品選択中`, `${activeSelectedItems.length} parts selected`)}
                    </span>
                    {sameSymbolCount > 1 ? (
                      <button
                        type="button"
                        className="schematic-fp-btn schematic-fp-btn-secondary"
                        onClick={handleSelectSameSymbol}
                        title={uiText('同じシンボルを持つ部品をすべて選択', 'Select all parts using this symbol')}
                      >
                        {uiText(`同シンボル全選択 (${sameSymbolCount})`, `Select same symbol (${sameSymbolCount})`)}
                      </button>
                    ) : null}
                  </>
                ) : null}
              </div>
            </div>

            <div className="schematic-fp-split">
              {/* Left Pane: Footprint Libraries */}
              <section className="schematic-fp-pane" aria-label={uiText('ライブラリ一覧', 'Footprint libraries')}>
                <div className="schematic-fp-pane-head">
                  <span className="schematic-fp-pane-title">{uiText('ライブラリ', 'Libraries')}</span>
                  <span className="schematic-fp-pane-count">{footprintLibraries.length}</span>
                </div>
                <input
                  type="search"
                  className="schematic-fp-pane-search"
                  value={libraryFilter}
                  onChange={(event) => setLibraryFilter(event.target.value)}
                  placeholder={uiText('ライブラリ絞り込み', 'Filter libraries')}
                  aria-label={uiText('ライブラリ絞り込み', 'Filter libraries')}
                />
                <div className="schematic-fp-pane-list" role="listbox" aria-label={uiText('ライブラリ', 'Libraries')}>
                  <button
                    type="button"
                    role="option"
                    aria-selected={selectedLibrary === null && !isGlobalFootprintSearch}
                    className={`schematic-fp-lib-item${selectedLibrary === null && !isGlobalFootprintSearch ? ' is-active' : ''}`}
                    onClick={() => {
                      setSelectedLibrary(null);
                      setFootprintQuery('');
                    }}
                  >
                    <span className="schematic-fp-lib-name">{uiText('すべて', 'All libraries')}</span>
                    <span className="schematic-fp-lib-count">{footprintIndex.length}</span>
                  </button>
                  {indexLoading ? (
                    <p className="schematic-fp-pane-empty">{uiText('読込中…', 'Loading…')}</p>
                  ) : indexError ? (
                    <p className="schematic-fp-pane-empty">{indexError}</p>
                  ) : (
                    footprintLibraries.map((lib) => {
                      const active = selectedLibrary === lib.name && !isGlobalFootprintSearch;
                      return (
                        <button
                          key={lib.name}
                          type="button"
                          role="option"
                          aria-selected={active}
                          className={`schematic-fp-lib-item${active ? ' is-active' : ''}`}
                          onClick={() => {
                            setSelectedLibrary(lib.name);
                            setFootprintQuery('');
                          }}
                          title={lib.name}
                        >
                          <span className="schematic-fp-lib-name">{lib.name}</span>
                          <span className="schematic-fp-lib-count">{lib.count}</span>
                        </button>
                      );
                    })
                  )}
                </div>
              </section>

              {/* Center Pane: Schematic Components */}
              <section className="schematic-fp-pane schematic-fp-pane-center" aria-label={uiText('コンポーネント一覧', 'Components')}>
                <div className="schematic-fp-pane-head">
                  <span className="schematic-fp-pane-title">{uiText('コンポーネント', 'Components')}</span>
                  <label className="schematic-fp-check">
                    <input
                      type="checkbox"
                      checked={props.showOnlyUnassigned}
                      onChange={(event) => props.onSetShowOnlyUnassigned(event.target.checked)}
                    />
                    <span>{uiText(`未割当のみ (${props.unassignedCount})`, `Unassigned (${props.unassignedCount})`)}</span>
                  </label>
                </div>
                <input
                  type="search"
                  className="schematic-fp-pane-search"
                  value={componentQuery}
                  onChange={(event) => setComponentQuery(event.target.value)}
                  placeholder={uiText('RefDes・Symbol・Footprint を検索', 'Search RefDes, symbol, or footprint')}
                  aria-label={uiText('部品を検索', 'Search components')}
                />
                <div className="schematic-fp-pane-list" role="listbox" aria-label={uiText('コンポーネント', 'Components')}>
                  {visibleComponentItems.length === 0 ? (
                    <p className="schematic-fp-pane-empty">
                      {props.visibleSymbolFootprintRows.length === 0
                        ? uiText('未割当の部品はありません', 'No unassigned components')
                        : uiText('一致する部品がありません', 'No matching components')}
                    </p>
                  ) : (
                    visibleComponentItems.map(({ row, currentSym, currentFp, isMissing, isChanged }) => {
                      const isSelected = selectedSet.has(row.componentId);
                      return (
                        <button
                          key={row.componentId}
                          type="button"
                          role="option"
                          aria-selected={isSelected}
                          className={`schematic-fp-comp-row${isSelected ? ' is-selected' : ''}${isMissing ? ' is-missing' : ''}${isChanged ? ' is-changed' : ''}`}
                          onClick={(event) => handleSelectComponent(row.componentId, event)}
                        >
                          <span className="schematic-fp-refdes">{row.refdes}</span>
                          <span className="schematic-fp-comp-meta">
                            <span className="schematic-fp-comp-fp" title={currentFp || UNASSIGNED}>
                              {currentFp || uiText('（未割当）', '(unassigned)')}
                            </span>
                            <span className="schematic-fp-comp-sym" title={currentSym}>
                              {currentSym || '—'}
                            </span>
                          </span>
                          <span className={`schematic-fp-status ${isChanged ? 'is-changed' : isMissing ? 'is-warning' : 'is-ok'}`}>
                            {isChanged ? uiText('変更', 'Edit') : isMissing ? uiText('未', 'None') : 'OK'}
                          </span>
                        </button>
                      );
                    })
                  )}
                </div>

                {primaryItem ? (
                  <div className="schematic-fp-inspector">
                    <div className="schematic-fp-inspector-row">
                      <span className="schematic-fp-inspector-label">{labelText('footprintField')}</span>
                      <input
                        className={`schematic-fp-input${primaryItem.isMissing ? ' is-missing' : ''}${primaryItem.fpChanged ? ' is-changed' : ''}`}
                        list="fp-modal-available-footprints"
                        value={activeSelectedItems.length === 1 ? primaryItem.currentFp : ''}
                        placeholder={
                          activeSelectedItems.length === 1
                            ? uiText('右の一覧から選択、または入力', 'Pick from right pane or type')
                            : uiText(`${activeSelectedItems.length} 部品に一括入力 / 右欄から選択`, `Apply to ${activeSelectedItems.length} selected parts`)
                        }
                        disabled={props.busy}
                        aria-label={`Footprint for ${primaryItem.row.refdes}`}
                        onChange={(event) => {
                          for (const id of selectedIds) {
                            props.onUpdatePendingFootprint(id, event.target.value);
                          }
                        }}
                        onInput={(event) => props.onSearchKicadFootprints(event.currentTarget.value)}
                      />
                    </div>
                    {activeSelectedItems.length === 1 ? (
                      <div className="schematic-fp-inspector-row">
                        <span className="schematic-fp-inspector-label">{labelText('symbolField')}</span>
                        <div className="schematic-fp-inspector-sym">
                          <input
                            className={`schematic-fp-input${primaryItem.symChanged ? ' is-changed' : ''}`}
                            list="fp-modal-available-symbols"
                            value={primaryItem.currentSym}
                            placeholder="symbol_ref"
                            disabled={props.busy}
                            aria-label={`Symbol for ${primaryItem.row.refdes}`}
                            onChange={(event) => props.onUpdatePendingSymbol(primaryItem.row.componentId, event.target.value)}
                          />
                          {(props.symbolIndex?.length ?? 0) > 0 || props.onSearchSymbols ? (
                            <button
                              type="button"
                              className="schematic-fp-btn schematic-fp-btn-secondary"
                              disabled={props.busy}
                              onClick={() => setSymbolPickerTargetId(primaryItem.row.componentId)}
                            >
                              {uiText('選択…', 'Browse…')}
                            </button>
                          ) : null}
                        </div>
                      </div>
                    ) : null}
                  </div>
                ) : null}
              </section>

              {/* Right Pane: Filtered Footprints */}
              <section className="schematic-fp-pane" aria-label={uiText('フットプリント一覧', 'Footprints')}>
                <div className="schematic-fp-pane-head">
                  <span className="schematic-fp-pane-title">
                    {isGlobalFootprintSearch
                      ? uiText('検索結果（全ライブラリ）', 'Search results')
                      : selectedLibrary ?? uiText('全フットプリント', 'All footprints')}
                  </span>
                  <span className="schematic-fp-pane-count">{filteredFootprints.length}</span>
                </div>
                <input
                  type="search"
                  className="schematic-fp-pane-search"
                  value={footprintQuery}
                  onChange={(event) => setFootprintQuery(event.target.value)}
                  placeholder={uiText('全ライブラリから検索（例: 0603, LQFP）', 'Search all footprints (e.g. 0603, LQFP)')}
                  aria-label={uiText('フットプリントを検索', 'Search footprints')}
                />
                <div className="schematic-fp-pane-sub">
                  {activeSelectedItems.length > 0
                    ? uiText(
                        `クリックで ${activeSelectedItems.length === 1 ? primaryItem!.row.refdes : `${activeSelectedItems.length} 部品`} に割当（Ctrl/Shift 複数選択可）`,
                        `Click to assign to ${activeSelectedItems.length === 1 ? primaryItem!.row.refdes : `${activeSelectedItems.length} parts`} (Ctrl/Shift multi-select)`,
                      )
                    : uiText('左の中央欄から部品を選択してください', 'Select a component from the center pane')}
                </div>
                <div className="schematic-fp-pane-list" role="listbox" aria-label={uiText('フットプリント', 'Footprints')}>
                  {indexLoading ? (
                    <p className="schematic-fp-pane-empty">{uiText('フットプリントを読み込み中…', 'Loading footprints…')}</p>
                  ) : indexError ? (
                    <p className="schematic-fp-pane-empty">{indexError}</p>
                  ) : visibleFootprints.length === 0 ? (
                    <p className="schematic-fp-pane-empty">{uiText('一致するフットプリントがありません', 'No matching footprints')}</p>
                  ) : (
                    <>
                      {visibleFootprints.map((entry) => {
                        const isCurrent = primaryItem?.currentFp.trim() === entry.ref;
                        return (
                          <button
                            key={entry.ref}
                            type="button"
                            role="option"
                            aria-selected={isCurrent}
                            disabled={props.busy || selectedIds.length === 0}
                            className={`schematic-fp-fp-item${isCurrent ? ' is-current' : ''}`}
                            onClick={() => assignFootprintToSelection(entry.ref)}
                            title={entry.ref}
                          >
                            <span className="schematic-fp-fp-name">{entry.name}</span>
                            {isGlobalFootprintSearch || selectedLibrary === null ? (
                              <span className="schematic-fp-fp-lib">{entry.library}</span>
                            ) : null}
                          </button>
                        );
                      })}
                      {filteredFootprints.length > visibleFootprints.length ? (
                        <p className="schematic-fp-pane-truncated">
                          {uiText(
                            `先頭 ${MAX_VISIBLE_FOOTPRINTS} 件を表示中（全 ${filteredFootprints.length} 件）。検索語やライブラリで絞り込んでください。`,
                            `Showing first ${MAX_VISIBLE_FOOTPRINTS} of ${filteredFootprints.length}. Refine search or pick a library.`,
                          )}
                        </p>
                      ) : null}
                    </>
                  )}
                </div>
              </section>
            </div>

            <datalist id="fp-modal-available-footprints">
              {props.availableFootprints.map((footprint) => (
                <option key={footprint} value={footprint} />
              ))}
            </datalist>
            <datalist id="fp-modal-available-symbols">
              {props.availableSymbols.map((symbol) => (
                <option key={symbol} value={symbol} />
              ))}
            </datalist>

            <div className="schematic-fp-footer">
              <span className="schematic-fp-footer-note">
                {changedCount > 0
                  ? uiText(`${changedCount} 件の未適用変更があります`, `${changedCount} unapplied changes`)
                  : uiText('変更は「適用」で確定します', 'Click Apply to commit changes')}
              </span>
              <div className="schematic-fp-footer-actions">
                <button type="button" className="schematic-fp-btn schematic-fp-btn-secondary" onClick={props.onClose}>
                  {uiText('キャンセル', 'Cancel')}
                </button>
                <button type="button" className="schematic-fp-btn" disabled={props.busy} onClick={props.onApply}>
                  {uiText('適用', 'Apply')}
                </button>
              </div>
            </div>
          </>
        )}
      </Modal>

      <LibraryBrowserModal
        open={symbolPickerTargetId !== null}
        title={activeSymbolTarget
          ? uiText(`${activeSymbolTarget.row.refdes} のシンボルを選択`, `Pick symbol for ${activeSymbolTarget.row.refdes}`)
          : uiText('シンボルを選択', 'Pick symbol')}
        noun={uiText('シンボル', 'Symbols')}
        categories={symbolCategories}
        loading={props.symbolIndexState === 'loading' && (props.symbolIndex?.length ?? 0) === 0}
        loadError={props.symbolIndexState === 'error' ? uiText('シンボルライブラリを読み込めませんでした', 'Could not load symbol library') : null}
        columns={symbolColumns}
        rowKey={(row) => row.key}
        rowText={(row) => `${row.key} ${row.name} ${row.reference} ${row.library}`}
        search={searchSymbolsFn}
        searchPlaceholder={uiText('シンボルを検索（例: STM32, LDO, C_Small）', 'Search symbols (e.g. STM32, LDO, C_Small)')}
        currentKey={activeSymbolTarget?.currentSym ?? null}
        onPick={(row) => {
          if (symbolPickerTargetId) {
            props.onUpdatePendingSymbol(symbolPickerTargetId, row.key);
          }
          setSymbolPickerTargetId(null);
        }}
        onClose={() => setSymbolPickerTargetId(null)}
      />
    </>
  );
}
