import { useState, type ComponentProps, type Dispatch, type SetStateAction } from 'react';
import { useKeyBinding, useKeyShortcut } from '../common/keyboard';
import type { Viewport } from '../common/useCanvasViewport';
import { netLabelName, type HierarchyCanvasModel } from './hierarchyCanvas';
import type { PropertiesTarget } from './PropertiesModal';
import type { SymbolUnitsModal } from './SymbolUnitsModal';
import { physicalComponentId } from './symbolUnits';
import type { useSheetSelection } from './useSheetSelection';
import type { SchematicWorkspaceProps } from './workspaceTypes';

type Props = Pick<SchematicWorkspaceProps, 'project' | 'selectedComponentId' | 'onFlushForSymbolUnits'
  | 'onSymbolUnitsApplied' | 'onSelectComponent' | 'onSelectComponents'>;
type Params = {
  props: Props;
  hierarchyCanvas: Pick<HierarchyCanvasModel, 'labels'>;
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'selectedLabelKey' | 'clear'>;
  flushLabels: () => Promise<void>;
  setViewport: Dispatch<SetStateAction<Viewport>>;
};

/** Owns editor dialog targets and the flush/adoption sequence for symbol units. */
export function useSchematicDialogs({ props, hierarchyCanvas, sheetSelection, flushLabels, setViewport }: Params) {
  const [showSheetSettings, setShowSheetSettings] = useState(false);
  const [showExtraction, setShowExtraction] = useState(false);
  const [unitTarget, setUnitTarget] = useState<string | null>(null);
  const [propertiesTarget, setPropertiesTarget] = useState<PropertiesTarget | null>(null);
  const [showStaleValues, setShowStaleValues] = useState(false);
  /// What the properties key opens on: a selected label first — it is the
  /// narrower selection, made by clicking on top of a part's pins — then the
  /// selected part. Module terminals and instances have their own panel.
  function selectedPropertiesTarget(): PropertiesTarget | null {
    const key = sheetSelection.selectedLabelKey;
    if (key) {
      const net = netLabelName(key);
      if (net !== null) {
        return { kind: 'label', key, name: net, pin: null };
      }
      const pinLabel = hierarchyCanvas.labels.find((candidate) => candidate.key === key);
      if (pinLabel) {
        return { kind: 'label', key, name: pinLabel.name, pin: pinLabel.pin };
      }
    }
    const selected = props.selectedComponentId;
    if (!selected) {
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
    showSheetSettings, setShowSheetSettings, showExtraction, setShowExtraction, unitTarget,
    setUnitTarget, propertiesTarget, setPropertiesTarget, showStaleValues, setShowStaleValues,
    flushForSymbolUnits, applySymbolUnits,
  };
}
