/// What is selected on the sheet, and what Delete means for it.
///
/// The sheet holds several kinds of selectable thing, and they cannot share one
/// selection: a wire is selected by naming a net, which the controller owns,
/// while a label or a rectangle exists only in the layout, which the canvas
/// owns. So there are two selections, and Delete has to decide between them.
///
/// Delete also means something different for each kind — un-draw, remove, clear
/// a name, put a placement back — so the decision is an order, and **the order
/// below is the rule**:
///
/// 1. **A rectangle or note.** An object of its own, unlike a net label, so
///    Delete takes it off the sheet outright.
/// 2. **A pin's name.** Clearing it takes the pin off its net — the same
///    operation the label tool performs with an empty name.
/// 3. **A free-standing label.** Taken off the sheet. The net it named is left
///    alone: other things may still be on it, and a net is not the label's to
///    delete.
/// 4. **A net name dragged off its wire.** Not an object at all — only its
///    placement can be deleted, which returns it to the wire.
///
/// Anything not matched is left to the caller, which passes Delete on to the
/// controller (a selected component, or a wire the netlist owns).
///
/// One thing this order deliberately does *not* do is guess. A press on a
/// wire's name selects the wire, never the name — one object is selected at a
/// time or Delete has to guess, and the thing under that hit box an operator
/// means is the wire. Dragging the name still moves it: that runs off the
/// press, not off the selection.

import { useState } from 'react';

type Params = {
  canEditCircuit: boolean;
  canEditLayout: boolean;
  /// The wire the controller has selected, if any.
  selectedNetLineKey: string | null;
  /// Remove the selected rectangle or note. Answers whether there was one.
  deleteSelectedAnnotation: () => boolean;
  /// The pin a label names, when the key belongs to a pin-bound label.
  pinOfLabel: (key: string) => string | null;
  /// The net a key names, when it belongs to a free-standing label.
  netOfLabel: (key: string) => string | null;
  /// Whether this label has been dragged off where the sheet would draw it.
  hasPlacement: (key: string) => boolean;
  onBeginLayoutChange: () => void;
  onLabelPin: (pin: string, netName: string) => void;
  clearLabelPlacement: (key: string) => void;
  removeNetLabel: (key: string) => Promise<void> | void;
  /// Delete several labels at once — a marquee's worth. Answers whether any
  /// was deleted.
  deleteLabels: (keys: string[]) => boolean;
};

export function useSheetSelection(params: Params) {
  const [selectedLabelKey, setSelectedLabelKey] = useState<string | null>(null);
  /// A marquee selects many labels at once; one key here is the same as
  /// `selectedLabelKey`, and only then do the single-label commands apply.
  const [selectedLabelKeys, setSelectedLabelKeys] = useState<string[]>([]);

  const isSelected = (key: string) => selectedLabelKey === key || selectedLabelKeys.includes(key);
  const select = (key: string) => {
    setSelectedLabelKey(key);
    setSelectedLabelKeys([key]);
  };
  const selectMany = (keys: string[]) => {
    setSelectedLabelKey(keys.length === 1 ? keys[0] : null);
    setSelectedLabelKeys(keys);
  };
  const clear = () => {
    setSelectedLabelKey(null);
    setSelectedLabelKeys([]);
  };

  /// Delete what is selected. Answers whether it acted; `false` leaves the key
  /// to the controller.
  function deleteSelection(): boolean {
    if (params.deleteSelectedAnnotation()) {
      return true;
    }

    if (selectedLabelKeys.length > 1) {
      const acted = params.deleteLabels(selectedLabelKeys);
      clear();
      return acted;
    }

    const key = selectedLabelKey;
    if (!key) {
      return false;
    }

    const pin = params.pinOfLabel(key);
    if (pin !== null) {
      if (!params.canEditCircuit) {
        return false;
      }
      params.onLabelPin(pin, '');
      params.clearLabelPlacement(key);
      clear();
      return true;
    }

    if (params.netOfLabel(key) !== null) {
      if (!params.canEditLayout) {
        return false;
      }
      void params.removeNetLabel(key);
      return true;
    }

    if (key.startsWith('net-label:')) {
      // When the wire is what is selected, Delete means the wire: putting its
      // name back instead would read as Delete having done nothing.
      if (params.selectedNetLineKey && key === `net-label:${params.selectedNetLineKey}`) {
        return false;
      }
      if (!params.canEditLayout || !params.hasPlacement(key)) {
        return false;
      }
      params.onBeginLayoutChange();
      params.clearLabelPlacement(key);
      clear();
      return true;
    }

    return false;
  }

  return { selectedLabelKey, selectedLabelKeys, isSelected, select, selectMany, clear, deleteSelection };
}
