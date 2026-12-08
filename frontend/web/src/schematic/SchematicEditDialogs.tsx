import { NetLabelModal } from './NetLabelModal';
import { HierLabelModal } from './HierLabelModal';
import { SheetSettingsModal } from './SheetSettingsModal';
import { StaleValuesModal } from './StaleValuesModal';
import { SymbolUnitsModal } from './SymbolUnitsModal';
import { PropertiesModal } from './PropertiesModal';
import { AnnotationTextModal } from './AnnotationTextModal';
import { ModuleExtractionDialog } from './ModuleExtractionDialog';
import { physicalComponentId } from './symbolUnits';
import type { SchematicPageDto } from './types';
import type { useSchematicDialogs } from './useSchematicDialogs';
import type { useSchematicPlacementTools } from './useSchematicPlacementTools';
import type { useSheetAnnotations } from './useSheetAnnotations';
import type { useSheetViewPreferences } from './useSheetViewPreferences';
import type { SchematicWorkspaceProps } from './workspaceTypes';
import type { ToolMode } from './schematicInteractionHelpers';

type Props = Pick<SchematicWorkspaceProps, 'activeModuleId' | 'availableFootprints' | 'busy' | 'canEditCircuit' | 'canEditLayout' | 'onApplyStaleValueFixes' | 'onExtractionConfirmed' | 'onUpdateComponentProperties' | 'projectId' | 'selectedComponentIds' | 'staleValueFixes'> & {
  dialogs: ReturnType<typeof useSchematicDialogs>;
  placementTools: ReturnType<typeof useSchematicPlacementTools>;
  annotationTools: Pick<ReturnType<typeof useSheetAnnotations>, 'textTarget' | 'textDraft' | 'setTextTarget' | 'setTextDraft' | 'applyTextAnnotation'>;
  viewPreferences: ReturnType<typeof useSheetViewPreferences>;
  page: SchematicPageDto | null;
  applyPage: (page: SchematicPageDto | null) => void;
  schematicZoom: number;
  renameLabel: (key: string, name: string) => Promise<void>;
  activateTool: (tool: ToolMode) => void;
};

const PAGE_PRESETS: SchematicPageDto[] = [
  { name: 'A5', width_mm: 210, height_mm: 148 },
  { name: 'A4', width_mm: 297, height_mm: 210 },
  { name: 'A3', width_mm: 420, height_mm: 297 },
  { name: 'A2', width_mm: 594, height_mm: 420 },
  { name: 'US Letter', width_mm: 279.4, height_mm: 215.9 },
  { name: 'US Legal', width_mm: 355.6, height_mm: 215.9 },
];

/** Modal rendering is separate from canvas gestures and dialog lifecycle. */
export function SchematicEditDialogs(props: Props) {
  const {
    dialogs, placementTools, annotationTools, viewPreferences, page, applyPage, schematicZoom,
    renameLabel, activateTool,
  } = props;
  const {
    showSheetSettings, setShowSheetSettings, showExtraction, setShowExtraction, unitTarget,
    setUnitTarget, propertiesTarget, setPropertiesTarget, showStaleValues, setShowStaleValues,
  } = dialogs;
  const {
    labelTarget, setLabelTarget, labelDraft, setLabelDraft, labelBusy, labelHint, setLabelHint,
    hierLabelPromptOpen, setHierLabelPromptOpen, hierLabelDraft, setHierLabelDraft,
    setPlacingHierLabelName, existingNetNames, existingModulePortNames, applyNetLabel,
  } = placementTools;
  const {
    gridUnit, setGridUnit, gridStepMil, setGridStepMil, gridStepMm, gridPresetsMil,
    selectedGridPresetMil, setGridStepFromInput, sheetColors, setSheetColors,
  } = viewPreferences;
  const { textTarget, textDraft, setTextTarget, setTextDraft, applyTextAnnotation } = annotationTools;
  return <>
    <NetLabelModal
      open={labelTarget !== null}
      pin={labelTarget?.pin ?? ''}
      at={labelTarget?.at ?? null}
      value={labelDraft}
      busy={labelBusy}
      existingNets={existingNetNames}
      onChange={setLabelDraft}
      onApply={() => void applyNetLabel()}
      onCancel={() => setLabelTarget(null)}
    />
    <HierLabelModal
      open={hierLabelPromptOpen}
      value={hierLabelDraft}
      existingPorts={existingModulePortNames}
      onChange={setHierLabelDraft}
      onApply={() => {
        const name = hierLabelDraft.trim();
        if (!name) return;
        setHierLabelPromptOpen(false);
        setPlacingHierLabelName(name);
        activateTool('hierlabel');
      }}
      onCancel={() => {
        setHierLabelPromptOpen(false);
        activateTool('select');
      }}
    />
    <SheetSettingsModal
      open={showSheetSettings}
      canEditPage={props.canEditLayout}
      page={page}
      pagePresets={PAGE_PRESETS}
      onSelectPage={applyPage}
      gridUnit={gridUnit}
      onSetGridUnit={setGridUnit}
      gridStepMil={gridStepMil}
      gridStepMm={gridStepMm}
      gridPresetsMil={gridPresetsMil}
      selectedGridPresetMil={selectedGridPresetMil}
      onSetGridStep={setGridStepFromInput}
      onSetGridPresetMil={setGridStepMil}
      zoom={schematicZoom}
      colors={sheetColors}
      onSetColors={setSheetColors}
      onClose={() => setShowSheetSettings(false)}
    />
    {showStaleValues ? (
      <StaleValuesModal
        fixes={props.staleValueFixes}
        busy={props.busy}
        onApply={props.onApplyStaleValueFixes}
        onClose={() => setShowStaleValues(false)}
      />
    ) : null}
    {unitTarget && props.activeModuleId ? <SymbolUnitsModal
      projectId={props.projectId} moduleId={props.activeModuleId} componentId={unitTarget}
      onClose={() => setUnitTarget(null)}
      onFlush={dialogs.flushForSymbolUnits}
      onApplied={dialogs.applySymbolUnits} /> : null}
    {propertiesTarget ? (
      <PropertiesModal
        target={propertiesTarget}
        canEdit={propertiesTarget.kind === 'label' && propertiesTarget.pin === null ? props.canEditLayout : props.canEditCircuit}
        busy={props.busy}
        availableFootprints={props.availableFootprints}
        existingNets={existingNetNames}
        onApplyComponent={props.onUpdateComponentProperties}
        onRenameLabel={renameLabel}
        onClose={() => setPropertiesTarget(null)}
      />
    ) : null}
    <AnnotationTextModal
      open={textTarget !== null}
      at={textTarget?.at ?? null}
      editing={Boolean(textTarget?.id)}
      value={textDraft}
      onChange={setTextDraft}
      onApply={applyTextAnnotation}
      onCancel={() => setTextTarget(null)}
    />
    {labelHint ? (
      <div className="schematic-label-prompt" role="status">
        <span>{labelHint}</span>
        <button type="button" onClick={() => setLabelHint(null)}>
          閉じる
        </button>
      </div>
    ) : null}
    <ModuleExtractionDialog
      open={showExtraction}
      projectId={props.projectId}
      activeModuleId={props.activeModuleId}
      selectedComponentIds={[...new Set(props.selectedComponentIds.filter(id => !id.startsWith("module-instance:")).map(physicalComponentId))]}
      onClose={() => setShowExtraction(false)}
      onConfirmed={props.onExtractionConfirmed}
    />
  </>;
}
