import { describeFailure } from '../common/messages';
import type { LocalizedMessage } from '../common/language';
import { Dispatch, SetStateAction, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { createSchematicPlacementCommands } from './schematicPlacementCommands';
import { createSchematicWireCommands } from './schematicWireCommands';
import type {
  SchematicGroupMove,
  SchematicModuleDto,
  SchematicNetLine,
  SchematicProjectDto
} from './types';
import { useChangeSets } from './useChangeSets';
import { useSchematicComponentCommands } from './useSchematicComponentCommands';
import { useSchematicHistory } from './useSchematicHistory';
import { useSchematicLayout } from './useSchematicLayout';
import { useSchematicLibrary } from './useSchematicLibrary';
import { useSchematicSelection } from './useSchematicSelection';
import { useSchematicSheet } from './useSchematicSheet';
export { defaultComponentValue } from './componentValues';
export type { SchematicWireEditIntent } from './schematicWireCommands';

type Params = {
  sheetVisible?: boolean;
  projectId: string;
  stateScopeKey?: string;
  canEditLayout?: boolean;
  canEditCircuit?: boolean;
  circuitModuleId?: string | null;
  canonicalModule?: SchematicModuleDto | null;
  onChildCircuitCommitted?: (moduleId: string) => void | Promise<void>;
  layoutEndpoint?: string;
  moduleInstanceIds?: string[];
  /// Module the sheet's instances belong to, so deleting one names its parent.
  moduleParentId?: string | null;
  project: SchematicProjectDto | null;
  componentCount: number;
  setProject: Dispatch<SetStateAction<SchematicProjectDto | null>>;
  ensureProjectExists: () => Promise<SchematicProjectDto>;
  setBusy: Dispatch<SetStateAction<boolean>>;
  setStatus: (message: LocalizedMessage) => void;
};

export function useSchematicController({
  sheetVisible = true,
  projectId,
  stateScopeKey = projectId,
  canEditLayout = true,
  canEditCircuit = true,
  circuitModuleId = null,
  canonicalModule = null,
  onChildCircuitCommitted,
  layoutEndpoint = `/api/v1/projects/${projectId}/schematic/layout`,
  moduleInstanceIds = [],
  moduleParentId = null,
  project,
  componentCount,
  setProject,
  ensureProjectExists,
  setBusy,
  setStatus,
}: Params) {
  /// Bumped whenever the sheet the backend holds may have moved on, so its
  /// resolved geometry is asked for again.
  const [sheetRevision, setSheetRevision] = useState(0);
  const [showAddPartsOverlay, setShowAddPartsOverlay] = useState(false);
  const {
    loadSymbolGraphics, libraryParts, symbolLibraryItems, availableFootprints,
    availableSymbols, symbolGraphics, symbolGraphicsVersion, symbolIndex,
    loadingLibrary, indexState, searchSymbols,
    reloadSymbolData, searchKicadFootprints, loadLibraryParts, ensureSymbolGraphic,
  } = useSchematicLibrary({ projectId, project, setStatus, browsing: showAddPartsOverlay, sheetVisible });
  const activeScope = useRef({ projectId, stateScopeKey });
  activeScope.current = { projectId, stateScopeKey };
  const groupWrite = useRef<Promise<void> | null>(null);
  const {
    pushHistory, adoptServerProject, undo, redo, registerLayoutHistoryAdapter, historyToken,
  } = useSchematicHistory({
    projectId, stateScopeKey, circuitModuleId, setProject, onChildCircuitCommitted, setBusy, setStatus,
    // Layout is composed below so history resets run before its hydration effect.
    forgetPendingWrite: () => forgetPendingWrite(),
    flushLayoutWrite: async () => { await flushLayoutWrite(); await groupWrite.current; },
    onSheetChanged: () => setSheetRevision((previous) => previous + 1),
  });

  /// Every edit to the circuit goes out as a changeset, scoped to the sheet
  /// being edited, and the project that comes back replaces the one held here.
  const changeSets = useChangeSets({
    projectId,
    circuitModuleId,
    ensureProjectExists,
    setProject,
    onChildCircuitCommitted,
  });


  useEffect(() => {
    setInstancePositions({});
  }, [stateScopeKey]);

  /// Where every symbol and module block sits, and keeping that in step with
  /// the copy the server holds. Everything about placements — hydrating them,
  /// merging an incoming project against a drag in progress, the debounced
  /// write-back — lives there.
  ///
  /// It has to be called *below* the reset above, not with the other state at
  /// the top: effects run in the order their hooks are called, and on a sheet
  /// switch the reset clears the instance placements while the hook's hydration
  /// fills them in for the new sheet. Called first, the hook hydrates and the
  /// reset then wipes what it just put there — every module block on the sheet
  /// disappears until the next project update.
  const {
    componentPositions,
    instancePositions,
    setInstancePositions,
    componentPositionsForCanvas,
    componentRotationsForCanvas,
    moveComponentTo,
    moveModuleInstanceTo,
    nudgeComponent,
    rotateComponent,
    seedComponentPlacement,
    seedInstancePlacement,
    flushLayoutWrite,
    forgetPendingWrite,
  } = useSchematicLayout({
    projectId,
    stateScopeKey,
    layoutEndpoint,
    canEditLayout,
    canEditCircuit,
    circuitModuleId,
    project,
    setProject,
    historyToken,
    onStatus: setStatus,
    onSheetChanged: () => setSheetRevision((previous) => previous + 1),
  });

  const sheet = useSchematicSheet(sheetVisible ? projectId : null, circuitModuleId, `${stateScopeKey}:${sheetRevision}`);

  /// Something wrote to the project's layout, so the drawing the backend
  /// resolves from it has changed and must be fetched again.
  ///
  /// The placement write-back calls this for itself. Route and label placements
  /// are written back by the canvas, which has its own endpoint call and no
  /// other way to say it changed the sheet — without this a moved label keeps
  /// the stub the backend routed to where it used to be, until the page is
  /// reloaded.
  const notifySheetChanged = useCallback(() => {
    setSheetRevision((previous) => previous + 1);
  }, []);

  useEffect(() => {
    const onFlushBeforeSave = (event: Event) => {
      const detail = (event as CustomEvent<{ promises?: Promise<void>[] }>).detail;
      const pending = (async () => {
        await flushLayoutWrite();
        await groupWrite.current;
      })();
      detail?.promises?.push(pending);
    };
    window.addEventListener('air-desktop:flush-before-save', onFlushBeforeSave);
    return () => window.removeEventListener('air-desktop:flush-before-save', onFlushBeforeSave);
  }, [flushLayoutWrite]);

  // The sheet on screen is the backend's drawing. If a refresh failed, what is
  // shown is the previous one — say so rather than letting it pass for current.
  useEffect(() => {
    if (sheet.staleError) {
      setStatus({ ja: `図面を更新できませんでした (${sheet.staleError}) — 表示は最新ではありません`, en: `Could not refresh the schematic (${sheet.staleError}). The displayed version is out of date.` });
    }
  }, [sheet.staleError, setStatus]);

  // The project's own shape changing (a part added, a net rewired) means the
  // drawing did too.
  useEffect(() => {
    setSheetRevision((previous) => previous + 1);
  }, [project?.schematic, project?.library, canonicalModule]);

  // Current world position of a server-resolved pin. A live placement can only
  // translate that exact anchor while its drag is in flight; an absent server
  // anchor is absent, never reconstructed from symbol cells on the client.
  function pinAnchorFor(token: string): { x: number; y: number } | null {
    const anchor = sheet.pinAnchors.find((candidate) => candidate.pin === token);
    if (!anchor) return null;
    const live = componentPositions[anchor.view_id ?? anchor.component_id];
    return {
      x: anchor.x + (live ? live.x - anchor.placement_x : 0),
      y: anchor.y + (live ? live.y - anchor.placement_y : 0),
    };
  }

  // The wires on the sheet are resolved by the backend: which pins each net
  // joins, and where the wire between them runs. The editor turns that into the
  // line records its canvas and selection code work with, and decides none of
  // it itself. Legacy routes are re-anchored while a symbol is dragged. An
  // authored wire is not: changing its points behind the operator's back would
  // make the drawing and persisted geometry disagree.
  const allSchematicNetLines = useMemo<SchematicNetLine[]>(
    () =>
      sheet.wires.map((wire) => {
        const start = wire.points[0] ?? [0, 0];
        const end = wire.points[wire.points.length - 1] ?? start;
        const startAnchor = wire.authored ? null : pinAnchorFor(wire.from_pin);
        const endAnchor = wire.authored ? null : pinAnchorFor(wire.to_pin);
        return {
          key: wire.key,
          name: wire.net,
          authored: wire.authored,
          x1: startAnchor?.x ?? start[0],
          y1: startAnchor?.y ?? start[1],
          x2: endAnchor?.x ?? end[0],
          y2: endAnchor?.y ?? end[1],
          fromPin: wire.from_pin,
          toPin: wire.to_pin,
        };
      }),
    [sheet.wires, sheet.pinAnchors, componentPositions],
  );

  const schematicNetLines = allSchematicNetLines;
  const {
    selectedComponentId, setSelectedComponentId, selectedComponentIds, setSelectedComponentIds,
    selectedPins, setSelectedPins, selectedNetLineKey, setSelectedNetLineKey, togglePinSelection,
    clearSelectedPins,
  } = useSchematicSelection({
    stateScopeKey, project, moduleInstanceIds, schematicNetLines, setStatus,
  });

  const {
    deleteSelectedNetLine, deleteNetLineByKey, findNetNameForPin, addSchematicWire,
    editSchematicWire, placeSchematicLabel, placeHierarchicalLabel, labelPin,
    reconnectLabelPin,
  } = createSchematicWireCommands({
    projectId, circuitModuleId, onChildCircuitCommitted, setProject,
    setSheetRevision, setBusy, setStatus, changeSets,
    sheet, allSchematicNetLines, selectedNetLineKey, setSelectedNetLineKey,
    setSelectedPins,
  });

  const {
    draftChangeSet, setDraftChangeSet, deleteSelectedComponent, deleteComponentById,
    prepareAddComponentDraft, applyDraftChangeSet, assignFootprintToComponents,
    assignFootprintToComponent, updateComponentProperties, staleValueFixes, applyStaleValueFixes,
    assignSymbolToComponent,
  } = useSchematicComponentCommands({
    project, componentCount, moduleParentId, changeSets, setBusy, setStatus, symbolGraphics,
    selectedComponentId, selectedComponentIds, setSelectedComponentId, setSelectedComponentIds,
    setSelectedPins,
  });
  const {
    beginComponentDrag, endComponentDrag, nudgeSelected, rotateSelectedComponent,
    placeSymbolItemToSchematic, placeSymbolGraphicToSchematic, createModuleAndPlaceInstance,
  } = createSchematicPlacementCommands({
    project, componentCount, moduleParentId, changeSets, setBusy, setStatus, selectedComponentId,
    selectedComponentIds,
    symbolLibraryItems, symbolGraphics, loadSymbolGraphics, seedComponentPlacement,
    seedInstancePlacement, flushLayoutWrite, nudgeComponent, rotateComponent, pushHistory,
    setShowAddPartsOverlay,
  });

  function moveGroup(move: SchematicGroupMove) {
    const previous = groupWrite.current;
    const token = historyToken();
    const write = async () => {
      try {
        await previous;
        await flushLayoutWrite();
        const response = await fetch(layoutEndpoint, {
          method: 'POST', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ ...move, merge: true, history_token: token }),
        });
        if (!response.ok) throw new Error(`${response.status} ${await response.text()}`);
        const updated: SchematicProjectDto = await response.json();
        if (activeScope.current.projectId !== projectId) return;
        if (activeScope.current.stateScopeKey === stateScopeKey) {
          await adoptServerProject(updated);
        } else {
          setProject(updated);
        }
      } catch (error) {
        setStatus({ ja: `回路の移動を保存できませんでした: ${describeFailure('ja', error)}`, en: `Could not save the move: ${describeFailure('en', error)}` });
      }
    };
    const request = write();
    groupWrite.current = request;
    return request.finally(() => {
      if (groupWrite.current === request) groupWrite.current = null;
    });
  }

  /// Put a no-connect cross on a pin, or take it off. A pin that already has
  /// something wired to it is refused: the cross would contradict the wire,
  /// which is exactly what ERC would then complain about.
  async function toggleNoConnect(pin: string) {
    const marked = (project?.schematic.layout?.no_connects ?? []).includes(pin);
    if (!marked && findNetNameForPin(pin)) {
      setStatus({ ja: `${pin} は接続済みのため未接続マークを付けられません`, en: `Pin ${pin} is already connected. Disconnect it before marking it as unconnected.` });
      return;
    }
    const draft = changeSets.draft(
      marked ? `clear no-connect on ${pin}` : `mark ${pin} no-connect`,
      [{ op: 'set_no_connect', pin, no_connect: !marked }],
    );
    try {
      await changeSets.send(draft);
      setStatus(marked ? { ja: `未接続マークを外しました: ${pin}`, en: `No-connect mark removed: ${pin}` } : { ja: `未接続マーク: ${pin}`, en: `No-connect mark added: ${pin}` });
    } catch (error) {
      setStatus({ ja: `エラー: ${describeFailure('ja', error)}`, en: `Error: ${describeFailure('en', error)}` });
    }
  }

  return {
    applySymbolUnitsProject: adoptServerProject,
    flushForSymbolUnits: flushLayoutWrite,
    draftChangeSet,
    setDraftChangeSet,
    componentPositions: componentPositionsForCanvas,
    componentRotations: componentRotationsForCanvas,
    instancePositions,
    selectedComponentId,
    setSelectedComponentId,
    selectedComponentIds,
    setSelectedComponentIds,
    selectedPins,
    selectedNetLineKey,
    setSelectedNetLineKey,
    showAddPartsOverlay,
    setShowAddPartsOverlay,
    libraryParts,
    symbolLibraryItems,
    availableFootprints,
    availableSymbols,
    symbolGraphics,
    symbolGraphicsVersion,
    symbolIndex,
    indexState,
    searchSymbols,
    reloadSymbolData,
    loadingLibrary,
    schematicNetLines,
    sheet,
    undo,
    redo,
    pushLayoutHistory: pushHistory,
    registerLayoutHistoryAdapter,
    beginComponentDrag,
    endComponentDrag,
    notifySheetChanged,
    nudgeSelected,
    moveGroup,
    moveComponentTo,
    moveModuleInstanceTo,
    rotateSelectedComponent,
    togglePinSelection,
    clearSelectedPins,
    deleteSelectedNetLine,
    deleteNetLineByKey,
    addSchematicWire,
    editSchematicWire,
    placeSchematicLabel,
    placeHierarchicalLabel,
    labelPin,
    reconnectLabelPin,
    findNetNameForPin,
    deleteSelectedComponent,
    deleteComponentById,
    prepareAddComponentDraft,
    applyDraftChangeSet,
    loadLibraryParts,
    placeSymbolItemToSchematic,
    placeSymbolGraphicToSchematic,
    createModuleAndPlaceInstance,
    ensureSymbolGraphic,
    assignFootprintToComponent,
    assignFootprintToComponents,
    assignSymbolToComponent,
    updateComponentProperties,
    toggleNoConnect,
    staleValueFixes,
    applyStaleValueFixes,
    searchKicadFootprints,
  };
}
