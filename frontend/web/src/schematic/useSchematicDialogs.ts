import { useState, type ComponentProps, type Dispatch, type SetStateAction } from 'react';
import { useKeyBinding, useKeyShortcut } from '../common/keyboard';
import type { Viewport } from '../common/useCanvasViewport';
import { netLabelName, type HierarchyCanvasModel } from './hierarchyCanvas';
import type { PropertiesTarget } from './PropertiesModal';
import { moduleInstanceIdFromSelectionKey } from './schematicInteractionHelpers';
import type { SymbolUnitsModal } from './SymbolUnitsModal';
import { physicalComponentId } from './symbolUnits';
import type { useSheetSelection } from './useSheetSelection';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<
  SchematicWorkspaceProps,
  | 'project'
  | 'hierarchy'
  | 'activeModule'
  | 'selectedComponentId'
  | 'selectedComponentIds'
  | 'onFlushForSymbolUnits'
  | 'onSymbolUnitsApplied'
  | 'onSelectComponent'
  | 'onSelectComponents'
>;
type Params = {
  props: Props;
  hierarchyCanvas: Pick<HierarchyCanvasModel, 'labels' | 'instances'>;
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'selectedLabelKey' | 'clear'>;
  flushLabels: () => Promise<void>;
  setViewport: Dispatch<SetStateAction<Viewport>>;
};

/** Owns editor dialog targets and the flush/adoption sequence for symbol units. */
export function useSchematicDialogs({ props, hierarchyCanvas, sheetSelection, flushLabels, setViewport }: Params) {
  const [showSheetSettings, setShowSheetSettings] = useState(false);
  const [unitTarget, setUnitTarget] = useState<string | null>(null);
  const [propertiesTarget, setPropertiesTarget] = useState<PropertiesTarget | null>(null);
  const [showStaleValues, setShowStaleValues] = useState(false);

  /// What the properties key opens on: a selected label/port first, then a
  /// selected module instance or part.
  function selectedPropertiesTarget(): PropertiesTarget | null {
    const key = sheetSelection.selectedLabelKey;
    if (key) {
      if (key.startsWith('module-port:') && props.activeModule) {
        const portId = key.slice('module-port:'.length);
        const ports = props.activeModule.ports;
        const baseId = portId.replace(/\[\d+(?::\d+)?\]$/, '');
        const port = ports.find((candidate) => candidate.id === portId)
          ?? ports.find((candidate) => candidate.width > 1 && candidate.id === baseId);
        if (port) {
          return { kind: 'port', moduleId: props.activeModule.id, port };
        }
      }
      const net = netLabelName(key);
      if (net !== null) {
        return { kind: 'label', key, name: net, pin: null };
      }
      const pinLabel = hierarchyCanvas.labels.find((candidate) => candidate.key === key);
      if (pinLabel) {
        return { kind: 'label', key, name: pinLabel.name, pin: pinLabel.pin };
      }
    }
    const selected =
      props.selectedComponentId
      ?? (props.selectedComponentIds.length === 1 ? props.selectedComponentIds[0] : null);
    if (!selected) {
      return null;
    }
    const instanceId = moduleInstanceIdFromSelectionKey(selected);
    if (instanceId !== null) {
      const inst = props.activeModule?.instances.find((candidate) => candidate.id === instanceId);
      const summaryInst = props.hierarchy?.instances.find((candidate) => candidate.instance_id === instanceId);
      const rendered = hierarchyCanvas.instances.find((candidate) => candidate.id === instanceId);
      const moduleId = inst?.module_id ?? summaryInst?.module_id;
      if (moduleId) {
        const refdes = inst?.refdes ?? summaryInst?.refdes ?? rendered?.refdes ?? '';
        return {
          kind: 'module',
          moduleId,
          instanceId,
          refdes,
          name: rendered?.name ?? refdes,
          x: rendered?.x ?? 0,
          y: rendered?.y ?? 0,
          width: rendered?.width ?? 180,
          height: rendered?.height ?? 80,
        };
      }
      return null;
    }
    const component = (props.project?.schematic.components ?? []).find(
      (candidate) => candidate.id === physicalComponentId(selected),
    );
    return component ? { kind: 'component', component } : null;
  }

  const propertiesKey = useKeyBinding('schematic.properties');
  useKeyShortcut({
    enabled: propertiesTarget === null,
    key: propertiesKey,
    onTrigger: () => {
      if (document.querySelector('[aria-modal="true"]')) return;
      const target = selectedPropertiesTarget();
      if (target) setPropertiesTarget(target);
    },
  });

  async function flushForSymbolUnits() {
    await props.onFlushForSymbolUnits();
    await flushLabels();
  }

  const applySymbolUnits: ComponentProps<typeof SymbolUnitsModal>['onApplied'] = async (project, preview) => {
    await props.onSymbolUnitsApplied(project);
    sheetSelection.clear(); props.onSelectComponent(null); props.onSelectComponents([]);
    const views = preview.views;
    if (views.length) {
      const x = Math.min(...views.map(v => v.placement.x)) - 100, y = Math.min(...views.map(v => v.placement.y)) - 100;
      const right = Math.max(...views.map(v => v.placement.x + v.width)) + 100, bottom = Math.max(...views.map(v => v.placement.y + v.height)) + 100;
      setViewport(previous => { const width = Math.max(right - x, (bottom - y) * previous.width / previous.height); return { x, y, width, height: width * previous.height / previous.width }; });
    }
  };

  return {
    showSheetSettings, setShowSheetSettings, unitTarget,
    setUnitTarget, propertiesTarget, setPropertiesTarget, showStaleValues, setShowStaleValues,
    flushForSymbolUnits, applySymbolUnits,
  };
}
