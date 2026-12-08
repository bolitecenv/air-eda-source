import { useMemo, useState } from 'react';
import { useKeyShortcut } from '../common/keyboard';
import { parseSymbolRef } from './symbolGraphics';
import type { SchematicPoint } from './types';
import type { ToolMode } from './schematicInteractionHelpers';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps,
  'project' | 'activeModule' | 'placingModule' | 'onPlaceModuleInstance' | 'onCancelPlacingModule'
  | 'onCloseAddParts' | 'onEnsureSymbolGraphic' | 'onPlaceSymbolGraphic' | 'onLabelPin'
  | 'onPlaceSchematicLabel' | 'onPlaceHierarchicalLabel' | 'onLayoutPersisted'>;

/** Prompt → carry → drop/cancel transitions for symbols, modules and labels. */
export function useSchematicPlacementTools(props: Props, activateTool: (tool: ToolMode) => void) {
  const [placingSymbol, setPlacingSymbol] = useState<{ key: string; label: string } | null>(null);
  // Pin awaiting a net label, and the text being typed for it.
  /// Where the label tool was clicked, while the name is being asked for.
  /// `pin` is null when the click landed with no pin in reach — the label then
  /// goes on the sheet on its own, to be wired later.
  const [labelTarget, setLabelTarget] = useState<{ pin: string | null; at: SchematicPoint | null } | null>(null);
  const [labelDraft, setLabelDraft] = useState('');
  const [labelBusy, setLabelBusy] = useState(false);
  /// Said when a click had no pin near enough to name, so the tool does not
  /// just quietly do nothing.
  const [labelHint, setLabelHint] = useState<string | null>(null);
  /// The port name is asked for up front, before anything is placed — the
  /// modal that collects it.
  const [hierLabelPromptOpen, setHierLabelPromptOpen] = useState(false);
  const [hierLabelDraft, setHierLabelDraft] = useState('');
  /// The named port carried on the cursor, same as a part taken from the
  /// library: nothing is created until it is dropped, and dropping it near a
  /// pin connects that pin — elsewhere places the port with nothing
  /// connected yet, the way a hierarchical label can sit unwired in KiCad.
  const [placingHierLabelName, setPlacingHierLabelName] = useState<string | null>(null);
  function takeSymbolInHand(symbolKey: string) {
    const { base } = parseSymbolRef(symbolKey);
    const shortName = base.includes(':') ? base.split(':').pop() ?? base : base;
    setPlacingSymbol({ key: symbolKey, label: shortName });
    // Every press now drops the part, so whatever tool was selected is not the
    // one in effect. Saying so up front also leaves the sheet in select mode
    // once the part lands, which is what makes it draggable: `onStartDrag`
    // ignores a press under any other tool, so a part placed while the wire
    // tool was active could not be picked up at all.
    activateTool('select');
    props.onCloseAddParts();
    // A symbol picked out of a search has no geometry loaded yet, and the ghost
    // is drawn from it. Fetching it now means the part in hand looks like the
    // part rather than like a box, without holding the dialog open for it.
    void props.onEnsureSymbolGraphic(symbolKey);
  }

  function dropSymbolInHand(at: SchematicPoint) {
    if (!placingSymbol) return;
    props.onPlaceSymbolGraphic(placingSymbol.key, at);
    setPlacingSymbol(null);
  }

  useKeyShortcut({
    enabled: placingSymbol !== null,
    key: 'Escape',
    onTrigger: () => setPlacingSymbol(null),
  });

  /// The module in hand, dropped: mirrors dropSymbolInHand. The creation
  /// itself (both the module definition and the instance) happens on the
  /// drop, so cancelling before then costs nothing.
  function dropModuleInHand(at: SchematicPoint) {
    if (!props.placingModule) return;
    props.onPlaceModuleInstance(props.placingModule, at);
    props.onCancelPlacingModule();
    // Same reason as `takeSymbolInHand`: what was just placed has to be
    // movable, and only the select and move tools drag anything.
    activateTool('select');
  }

  useKeyShortcut({
    enabled: props.placingModule !== null,
    key: 'Escape',
    onTrigger: () => props.onCancelPlacingModule(),
  });

  useKeyShortcut({
    enabled: placingHierLabelName !== null,
    key: 'Escape',
    onTrigger: () => {
      setPlacingHierLabelName(null);
      activateTool('select');
    },
  });

  /// Net names already on this sheet, offered as completions in the modal.
  const existingNetNames = useMemo(
    () => Array.from(new Set((props.project?.schematic.nets ?? []).map((net) => net.name))).sort(),
    [props.project],
  );

  /// Ports the module being edited already has, offered as completions so
  /// naming a second pin the same as an existing port joins them.
  const existingModulePortNames = useMemo(
    () => Array.from(new Set((props.activeModule?.ports ?? []).map((port) => port.name))).sort(),
    [props.activeModule],
  );

  /// Apply the name typed into the modal, and put the label where the tool was
  /// clicked. A local label's electrical point is its saved coordinate, just as
  /// in KiCad: directly on a pin it names that pin; away from a pin the drawn
  /// authored wire is the connection. There is no pin-bound label stub.
  async function applyNetLabel() {
    const target = labelTarget;
    if (!target) {
      return;
    }
    const name = labelDraft.trim();

    if (!name) {
      // This is only reachable while editing a legacy pin-bound label. New
      // labels are removed as objects, not by changing a pin's cached net.
      if (!target.pin) {
        setLabelTarget(null);
        return;
      }
      setLabelBusy(true);
      try {
        await props.onLabelPin(target.pin, '');
        props.onLayoutPersisted();
        setLabelTarget(null);
      } finally {
        setLabelBusy(false);
      }
      return;
    }

    if (!target.pin && !target.at) {
      setLabelTarget(null);
      return;
    }
    setLabelBusy(true);
    try {
      await props.onPlaceSchematicLabel(name, target.at, target.pin);
      props.onLayoutPersisted();
      setLabelTarget(null);
    } finally {
      setLabelBusy(false);
    }
  }

  async function commitHierLabelPlacement(pin: string | null, at: SchematicPoint | null) {
    const name = placingHierLabelName;
    if (!name) {
      return;
    }
    setPlacingHierLabelName(null);
    activateTool('select');

    if (await props.onPlaceHierarchicalLabel(name, at, pin)) {
      props.onLayoutPersisted();
    }
  }

  return {
    placingSymbol, takeSymbolInHand, dropSymbolInHand, dropModuleInHand, labelTarget, setLabelTarget,
    labelDraft, setLabelDraft, labelBusy, labelHint, setLabelHint, hierLabelPromptOpen,
    setHierLabelPromptOpen, hierLabelDraft, setHierLabelDraft, placingHierLabelName,
    setPlacingHierLabelName, existingNetNames, existingModulePortNames, applyNetLabel,
    commitHierLabelPlacement,
  };
}
