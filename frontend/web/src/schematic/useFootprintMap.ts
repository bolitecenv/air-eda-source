/// Which footprint (and which symbol) each part on the sheet is mapped to.
///
/// A schematic symbol says what a part *is*; a footprint says what it looks
/// like on the board. Nothing can be laid out until every part has one, so the
/// dialog this feeds exists to find the ones that do not — hence the unassigned
/// count and the filter that shows only those.
///
/// Edits are staged, not applied as they are typed: `pendingFootprints` and
/// `pendingSymbols` hold what the operator has typed per part, and Apply turns
/// them into changesets. Footprint edits are grouped by value on the way out,
/// so assigning the same footprint to thirty parts is one request rather than
/// thirty.

import { useEffect, useMemo, useState } from 'react';

type Component = {
  id: string;
  refdes: string;
  footprint_ref: string | null;
  symbol_ref?: string | null;
};

type Params = {
  components: Component[];
  onAssignSymbol: (componentId: string, symbolRef: string) => void;
  onAssignFootprintToComponents: (componentIds: string[], footprintRef: string) => void;
};

/// What a part with no footprint carries instead of one.
const UNASSIGNED = 'UNKNOWN_FOOTPRINT';

export function useFootprintMap(params: Params) {
  const [open, setOpen] = useState(false);
  const [pendingFootprints, setPendingFootprints] = useState<Record<string, string>>({});
  const [pendingSymbols, setPendingSymbols] = useState<Record<string, string>>({});
  const [showOnlyUnassigned, setShowOnlyUnassigned] = useState(false);
  const [bulkSymbol, setBulkSymbol] = useState('');
  const [bulkFootprint, setBulkFootprint] = useState('');

  const symbolFootprintRows = useMemo(() => {
    const rows = params.components.map((component) => ({
      componentId: component.id,
      symbol: component.symbol_ref?.trim() || '',
      refdes: component.refdes,
      footprint: component.footprint_ref || UNASSIGNED,
    }));

    rows.sort((a, b) => a.refdes.localeCompare(b.refdes));
    return rows;
  }, [params.components]);

  const unassignedCount = useMemo(
    () => symbolFootprintRows.filter((row) => row.footprint === UNASSIGNED).length,
    [symbolFootprintRows],
  );

  const visibleSymbolFootprintRows = useMemo(
    () =>
      showOnlyUnassigned
        ? symbolFootprintRows.filter((row) => row.footprint === UNASSIGNED)
        : symbolFootprintRows,
    [symbolFootprintRows, showOnlyUnassigned],
  );

  /// Parts sharing a symbol, which is what makes a bulk assignment meaningful:
  /// every 0603 resistor on the sheet wants the same footprint.
  const symbolGroups = useMemo(() => {
    const grouped = new Map<string, { symbol: string; componentIds: string[]; unassigned: number }>();
    for (const row of symbolFootprintRows) {
      const bucket = grouped.get(row.symbol) ?? { symbol: row.symbol, componentIds: [], unassigned: 0 };
      bucket.componentIds.push(row.componentId);
      if (row.footprint === UNASSIGNED) {
        bucket.unassigned += 1;
      }
      grouped.set(row.symbol, bucket);
    }
    return Array.from(grouped.values()).sort((a, b) => a.symbol.localeCompare(b.symbol));
  }, [symbolFootprintRows]);

  // Keep the bulk target on a symbol that is still on the sheet.
  useEffect(() => {
    if (symbolGroups.length === 0) {
      if (bulkSymbol !== '') {
        setBulkSymbol('');
      }
      return;
    }
    if (!symbolGroups.some((group) => group.symbol === bulkSymbol)) {
      setBulkSymbol(symbolGroups[0].symbol);
    }
  }, [symbolGroups, bulkSymbol]);

  /// Turn what has been typed into assignments. Only changes are sent: a field
  /// left holding the value it already had is not an edit.
  function apply() {
    for (const [componentId, value] of Object.entries(pendingSymbols)) {
      const trimmed = value.trim();
      const row = symbolFootprintRows.find((candidate) => candidate.componentId === componentId);
      if (trimmed && row && trimmed !== row.symbol) {
        params.onAssignSymbol(componentId, trimmed);
      }
    }

    // Grouped by footprint on the way out: one request per distinct value
    // rather than one per part.
    const byFootprint: Record<string, string[]> = {};
    for (const [componentId, value] of Object.entries(pendingFootprints)) {
      const trimmed = value.trim();
      const row = symbolFootprintRows.find((candidate) => candidate.componentId === componentId);
      if (trimmed && row && trimmed !== row.footprint) {
        (byFootprint[trimmed] ??= []).push(componentId);
      }
    }
    for (const [footprint, ids] of Object.entries(byFootprint)) {
      params.onAssignFootprintToComponents(ids, footprint);
    }

    setOpen(false);
  }

  return {
    /// Opened fresh: whatever was typed and not applied last time is not an
    /// edit the operator is still making.
    openOverlay: () => {
      setPendingFootprints({});
      setPendingSymbols({});
      setOpen(true);
    },
    modal: {
      open,
      symbolFootprintRows,
      visibleSymbolFootprintRows,
      showOnlyUnassigned,
      unassignedCount,
      symbolGroups,
      bulkSymbol,
      bulkFootprint,
      pendingFootprints,
      pendingSymbols,
      onClose: () => setOpen(false),
      onSetShowOnlyUnassigned: setShowOnlyUnassigned,
      onSetBulkSymbol: setBulkSymbol,
      onSetBulkFootprint: setBulkFootprint,
      onUpdatePendingSymbol: (componentId: string, value: string) => {
        setPendingSymbols((previous) => ({ ...previous, [componentId]: value }));
      },
      onUpdatePendingFootprint: (componentId: string, value: string) => {
        setPendingFootprints((previous) => ({ ...previous, [componentId]: value }));
      },
      onApplyBulkFootprint: (symbol: string, footprint: string) => {
        const group = symbolGroups.find((item) => item.symbol === symbol);
        if (group && footprint.trim()) {
          params.onAssignFootprintToComponents(group.componentIds, footprint.trim());
        }
      },
      onApply: apply,
    },
  };
}
