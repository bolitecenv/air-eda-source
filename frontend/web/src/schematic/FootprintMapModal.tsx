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
  onClose: () => void;
  onSetShowOnlyUnassigned: (value: boolean) => void;
  onSetBulkSymbol: (value: string) => void;
  onSetBulkFootprint: (value: string) => void;
  onSearchKicadFootprints: (query: string) => void;
  onUpdatePendingSymbol: (componentId: string, value: string) => void;
  onUpdatePendingFootprint: (componentId: string, value: string) => void;
  onApplyBulkFootprint: (symbol: string, footprint: string) => void;
  onApply: () => void;
};

export function FootprintMapModal(props: Props) {
  if (!props.open) {
    return null;
  }

  return (
    <div className="overlay-backdrop" onClick={props.onClose}>
      <div className="overlay-panel" onClick={(event) => event.stopPropagation()}>
        <div className="overlay-header">
          <h3>Symbol / Footprint</h3>
          <button className="overlay-close" onClick={props.onClose}>
            ✕
          </button>
        </div>
        <div className="overlay-content">
          {props.symbolFootprintRows.length === 0 ? (
            <p className="empty-state">コンポーネントがありません</p>
          ) : (
            <>
              <div className="schematic-map-toolbar">
                <label className="schematic-map-check">
                  <input
                    type="checkbox"
                    checked={props.showOnlyUnassigned}
                    onChange={(event) => props.onSetShowOnlyUnassigned(event.target.checked)}
                  />
                  未割当のみ ({props.unassignedCount})
                </label>
              </div>

              {props.symbolGroups.length > 0 ? (
                <div className="schematic-map-bulk">
                  <select
                    className="schematic-map-bulk-symbol"
                    value={props.bulkSymbol}
                    onChange={(event) => props.onSetBulkSymbol(event.target.value)}
                  >
                    {props.symbolGroups.map((group) => (
                      <option key={group.symbol} value={group.symbol}>
                        {group.symbol} ({group.componentIds.length})
                      </option>
                    ))}
                  </select>
                  <input
                    className="schematic-map-input"
                    list="fp-modal-available-footprints"
                    value={props.bulkFootprint}
                    placeholder="footprint_ref (type to search KiCad)"
                    disabled={props.busy}
                    onChange={(event) => props.onSetBulkFootprint(event.target.value)}
                    onInput={(event) => {
                      props.onSearchKicadFootprints(event.currentTarget.value);
                    }}
                  />
                  <button
                    type="button"
                    className="schematic-map-bulk-apply"
                    disabled={props.busy || !props.bulkSymbol || !props.bulkFootprint.trim()}
                    onClick={() => {
                      props.onApplyBulkFootprint(props.bulkSymbol, props.bulkFootprint.trim());
                    }}
                  >
                    一括適用
                  </button>
                </div>
              ) : null}

              <div className="schematic-map-list">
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
                {props.visibleSymbolFootprintRows.length === 0 ? (
                  <p className="status">未割当はありません</p>
                ) : (
                  props.visibleSymbolFootprintRows.map((row) => {
                    const currentFp = props.pendingFootprints[row.componentId] ?? (row.footprint === 'UNKNOWN_FOOTPRINT' ? '' : row.footprint);
                    const currentSym = props.pendingSymbols[row.componentId] ?? row.symbol;
                    const fpChanged = currentFp.trim() !== '' && currentFp.trim() !== row.footprint;
                    const symChanged = currentSym.trim() !== '' && currentSym.trim() !== row.symbol;
                    return (
                      <div key={`fp-modal-${row.componentId}`} className="schematic-map-row">
                        <span>{row.refdes}</span>
                        <input
                          className={`schematic-map-input${symChanged ? ' schematic-map-input-changed' : ''}`}
                          list="fp-modal-available-symbols"
                          value={currentSym}
                          placeholder="symbol_ref"
                          disabled={props.busy}
                          onChange={(event) => {
                            props.onUpdatePendingSymbol(row.componentId, event.target.value);
                          }}
                        />
                        <input
                          className={`schematic-map-input${row.footprint === 'UNKNOWN_FOOTPRINT' && !fpChanged ? ' schematic-map-input-missing' : ''}${fpChanged ? ' schematic-map-input-changed' : ''}`}
                          list="fp-modal-available-footprints"
                          value={currentFp}
                          placeholder="footprint_ref (type to search KiCad)"
                          disabled={props.busy}
                          onChange={(event) => {
                            props.onUpdatePendingFootprint(row.componentId, event.target.value);
                          }}
                          onInput={(event) => {
                            props.onSearchKicadFootprints(event.currentTarget.value);
                          }}
                        />
                      </div>
                    );
                  })
                )}
              </div>

              <div style={{ marginTop: '12px', display: 'flex', justifyContent: 'flex-end', gap: '8px' }}>
                <button
                  type="button"
                  className="schematic-map-bulk-apply"
                  style={{ opacity: 0.7 }}
                  onClick={props.onClose}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  className="schematic-map-bulk-apply"
                  disabled={props.busy}
                  onClick={props.onApply}
                >
                  Apply
                </button>
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
