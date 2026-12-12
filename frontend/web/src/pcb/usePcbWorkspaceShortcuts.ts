import { useRef } from 'react';
import { useKeyBinding, useKeyShortcut, useUndoRedoShortcut } from '../common/keyboard';
import type { usePcbController } from './usePcbController';
import type { PcbWorkspaceProps } from './workspaceTypes';

type Options = {
  controller: Pick<ReturnType<typeof usePcbController>,
    | 'activeTool'
    | 'cancelPending'
    | 'flipSelectedParts'
    | 'flushPendingWrite'
    | 'parts'
    | 'redo'
    | 'rotateSelectedParts'
    | 'selectConnected'
    | 'selected'
    | 'selectedItems'
    | 'selectedPartIds'
    | 'setActiveTool'
    | 'setStatus'
    | 'toggleRouteLayer'
    | 'undo'
    | 'zoneTool'
    | 'zones'
  >;
  props: Pick<PcbWorkspaceProps, 'projectId' | 'setProject' | 'onShowInSchematic'>;
  viewMode: 'layout_2d' | 'view_3d' | 'preview_fab';
  toggleSeeThrough: () => void;
  fitBoard?: () => void;
  enabled?: boolean;
};

/** Keyboard commands and the flush-before-leaving contract of PCB cross-probing. */
export function usePcbWorkspaceShortcuts({ controller, props, viewMode, toggleSeeThrough, fitBoard, enabled = true }: Options) {
  const routeToolKey = useKeyBinding('pcb.route');
  const fitBoardKey = useKeyBinding('pcb.fit');
  const rotateKey = useKeyBinding('pcb.rotate');
  const flipKey = useKeyBinding('pcb.flip');
  const routeLayerKey = useKeyBinding('pcb.toggleRouteLayer');
  const refillZonesKey = useKeyBinding('pcb.refillZones');
  const selectConnectedKey = useKeyBinding('pcb.selectConnected');
  const showInSchematicKey = useKeyBinding('pcb.showInSchematic');
  const crossProbePendingRef = useRef(false);
  const seeThroughKey = useKeyBinding('pcb.toggleSeeThrough');

  useKeyShortcut({
    enabled: enabled && (viewMode === 'layout_2d'),
    key: seeThroughKey,
    onTrigger: toggleSeeThrough,
  });

  useKeyShortcut({
    enabled: enabled && viewMode === 'layout_2d' && controller.activeTool !== 'route',
    key: routeToolKey,
    onTrigger: () => controller.setActiveTool('route'),
  });

  useKeyShortcut({
    enabled: Boolean(fitBoard) && viewMode === 'layout_2d',
    key: fitBoardKey,
    onTrigger: () => fitBoard?.(),
  });

  useKeyShortcut({
    enabled: enabled && controller.activeTool !== 'move' && controller.activeTool !== 'zone',
    key: 'Escape',
    onTrigger: () => {
      if (document.querySelector('[aria-modal="true"]')) return;
      const hadPending = controller.cancelPending();
      if (!hadPending || controller.activeTool === 'text' || controller.activeTool === 'outline') {
        controller.setActiveTool('move');
      }
    },
  });

  useKeyShortcut({
    enabled: enabled && (controller.activeTool === 'zone' || controller.zoneTool.editingZoneId !== null),
    key: 'Escape',
    onTrigger: () => {
      if (document.querySelector('[aria-modal="true"]')) return;
      controller.zoneTool.cancel();
      controller.zoneTool.setEditingZoneId(null);
      if (controller.activeTool === 'zone') controller.setActiveTool('move');
    },
  });

  // KiCad's B: fill every zone against the board as it is now.
  useKeyShortcut({
    enabled: enabled && (viewMode === 'layout_2d' && controller.zones.length > 0 && !controller.zoneTool.busy),
    key: refillZonesKey,
    onTrigger: () => { void controller.zoneTool.refill(); },
  });

  useKeyShortcut({
    enabled: enabled && (controller.activeTool === 'route'),
    key: routeLayerKey,
    onTrigger: () => {
      controller.toggleRouteLayer();
    },
  });

  useUndoRedoShortcut({
    enabled: enabled && viewMode === 'layout_2d',
    onUndo: controller.undo,
    onRedo: controller.redo,
  });

  // KiCad's U: grow a track/via selection to its connected copper.
  const hasCopperSelection = controller.selectedItems.some((item) => item.kind === 'trace' || item.kind === 'via')
    || controller.selected?.kind === 'trace' || controller.selected?.kind === 'via';
  useKeyShortcut({
    enabled: enabled && (hasCopperSelection && controller.activeTool !== 'route'),
    key: selectConnectedKey,
    onTrigger: () => controller.selectConnected(),
  });

  // Cross-probe: jump to the selected part on the schematic.
  useKeyShortcut({
    enabled: enabled && (Boolean(props.onShowInSchematic)
      && (controller.selectedPartIds.length > 0 || controller.selected?.kind === 'part')),
    key: showInSchematicKey,
    onTrigger: () => {
      const id = controller.selected?.kind === 'part' ? controller.selected.id : controller.selectedPartIds[0];
      const part = controller.parts.find((item) => item.id === id);
      if (!part || crossProbePendingRef.current) return;
      crossProbePendingRef.current = true;
      void (async () => {
        try {
          await controller.flushPendingWrite();
          const response = await fetch(`/api/v1/projects/${props.projectId}`);
          if (!response.ok) throw new Error(`HTTP ${response.status}`);
          props.setProject?.(await response.json());
          props.onShowInSchematic?.({ componentId: part.componentId, componentPath: part.componentPath, refdes: part.refdes });
        } catch (error) {
          controller.setStatus(`回路図への移動に失敗しました: ${(error as Error).message}`);
        } finally {
          crossProbePendingRef.current = false;
        }
      })();
    },
  });

  // KiCad-style orientation shortcuts while a footprint is selected (or being moved).
  const hasPartSelection = controller.selectedPartIds.length > 0 || controller.selected?.kind === 'part';
  useKeyShortcut({
    enabled: enabled && (hasPartSelection || controller.selected?.kind === 'text'),
    key: rotateKey,
    onTrigger: () => controller.rotateSelectedParts(90),
  });
  useKeyShortcut({
    enabled: enabled && (hasPartSelection),
    key: flipKey,
    onTrigger: () => controller.flipSelectedParts(),
  });

  return { seeThroughKey, routeLayerKey, routeToolKey, fitBoardKey };
}
