import {usePublicReview} from './PublicReview';
import { useErrorText } from '../common/language';
import { useText } from '../common/language';
import { useActivityTimelinePreference, useWorkspaceTheme } from '../common/workspaceTheme';
import { useModuleOperations } from './useModuleOperations';
import { physicalComponentId } from '../schematic/symbolUnits';
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { SchematicWorkspace, useHierarchyNavigation, useSchematicController, type ModulePlacementDraft, type SchematicPoint } from '../schematic';
import type { SchematicModuleDto } from '../schematic/types';
import { PcbWorkspace } from '../pcb';
import { useAnalysisViewRequest } from '../analysis/useAnalysisViewRequest';
import { useDeleteShortcut, useKeyBinding, useKeyShortcut, useUndoRedoShortcut } from '../common/keyboard';
import { parseComponentPath, resolveCrossProbeModule } from '../common/crossProbe';
import {
  schematicSelectionItems,
  useSharedSelection,
  type SharedSelection,
  type SharedSelectionItem,
} from '../common/sharedSelection';
import { ProjectVersions } from '../ProjectVersions';
import { ProjectActivity, type ActivityTarget } from '../ProjectActivity';
import { useEditorSimulationCount } from '../simulation/editorRuns';
import { ImportReport } from '../ImportReport';
import { LibraryEditor } from '../library';
import { BomPage } from '../sourcing/BomPage';

import { projectForActiveModule, type ProjectDto } from './projectModel';
import { ProjectNavigation, PAGE_TITLES, type NavPage } from './ProjectNavigation';
import { useProjectSession } from './useProjectSession';
import {outputName} from './outputName';
import { exportBomCsv, exportNetlist, exportGerbers } from './projectExports';
import { ProjectSidebar } from './ProjectSidebar';
import { ProjectSettings,type Identity } from './ProjectSettings';
import { ProjectOverview } from './ProjectOverview';
import { EditorSettingsModal } from './EditorSettingsModal';
import { WorkspaceDialog } from './WorkspaceDialog';
import { WorkspaceIcon } from './WorkspaceIcon';
import { useCloudProjectSync } from './useCloudProjectSync';
import { useProjectSummary } from './useProjectSummary';
import '../styles/project-workspace.css';

import type { ProjectSummary } from './workspaceApi';
import type { RequireAuthOptions } from '../ProjectApp';

type ProjectWorkspaceProps = {
  accountAction?: ReactNode;
  projectId: string;
  onExit: () => void;
  guest?: boolean;
  onRequireAuth?: (opts?: RequireAuthOptions) => void;
  readOnlyAction?: (projectId: string, summary: ProjectSummary | null) => ReactNode;
};

export function ProjectWorkspace({
  projectId,
  onExit,
  accountAction,
  guest = false,
  onRequireAuth,
  readOnlyAction,
}: ProjectWorkspaceProps) {
  useWorkspaceTheme();
  const describeError = useErrorText();
  const uiText = useText();
  const hierarchyNavigation = useHierarchyNavigation(projectId);
  const { summary, error: summaryError, reload: reloadSummary } = useProjectSummary(projectId);
  const review=usePublicReview();
  const readOnly = !!review || summary?.can_edit !== true;
  const { project, setProject, liveSync, setLiveSync, status, setStatus, busy, setBusy, loadErrorStatus, ensureProjectExists, reloadProject } = useProjectSession(projectId, hierarchyNavigation.refresh, !readOnly);
  const [infoOpen,setInfoOpen]=useState(false);
  function infoSaved(result:Identity){
    setInfoOpen(false);
    setProject(prev=>prev&&prev.id===result.id?{...prev,name:result.name,info:result.info}:prev);
    void reloadSummary();
    void reloadProject();
  }
  const [sidebarCompact, setSidebarCompact] = useState(false);
  const [activityExpanded, setActivityExpanded] = useActivityTimelinePreference();
  const [activePage, setActivePage] = useState<NavPage>(() => {
    const view = new URLSearchParams(window.location.search).get('view');
    if(review)return view==='pcb'?'pcb':'schematic';
    return view && Object.prototype.hasOwnProperty.call(PAGE_TITLES, view) ? view as NavPage : 'main';
  });
  useEffect(() => {
    const url = new URL(window.location.href);
    if (activePage === 'main') url.searchParams.delete('view');
    else url.searchParams.set('view', activePage);
    window.history.replaceState(null, '', url);
  }, [activePage]);
  const editingPage = activePage === 'analysis' || activePage === 'symbol-library' || activePage === 'footprint-library';
  const analysisView = useAnalysisViewRequest(projectId, !readOnly);
  useEffect(() => { if (analysisView.request && !readOnly) setActivePage('analysis'); }, [analysisView.request?.id, readOnly]);
  const pcbDeleteHandlerRef = useRef<(() => void) | null>(null);
  const schematicDeleteHandlerRef = useRef<(() => boolean) | null>(null);
  const [showSettings, setShowSettings] = useState(false);

  const componentCount = useMemo(() => project?.schematic.components.length ?? 0, [project]);
  const projectName = project?.name && project.name !== 'AIR-eda demo project' ? project.name : projectId;

  const activeModuleId = hierarchyNavigation.activeModuleId ?? hierarchyNavigation.hierarchy?.top_module_id ?? null;
  const { removeModule, updateModule, updateModulePort } = useModuleOperations({
    projectId, activeModuleId,
    topModuleId: hierarchyNavigation.hierarchy?.top_module_id ?? null,
    setActiveModuleId: hierarchyNavigation.setActiveModuleId,
    refreshHierarchy: hierarchyNavigation.refresh,
    setProject, setBusy, setStatus,
  });
  const childModuleActive = Boolean(
    activeModuleId && hierarchyNavigation.hierarchy && activeModuleId !== hierarchyNavigation.hierarchy.top_module_id,
  );
  const canEditLayout = !readOnly && Boolean(activeModuleId);
  const canEditCircuit = !readOnly && Boolean(activeModuleId);
  const layoutEndpoint = activeModuleId && hierarchyNavigation.hierarchy?.top_module_id
    ? activeModuleId === hierarchyNavigation.hierarchy.top_module_id
      ? `/api/v1/projects/${projectId}/schematic/layout`
      : `/api/v1/projects/${projectId}/modules/${activeModuleId}/layout`
    : null;
  // Cross-probe, PCB → schematic: the part to point at once its sheet is up.
  const [schematicFocus, setSchematicFocus] = useState<{ moduleId: string; componentId: string; nonce: number } | null>(null);
  async function showInSchematic(part: { componentId: string; componentPath?: string; refdes: string }) {
    const topModuleId = hierarchyNavigation.hierarchy?.top_module_id;
    if (!topModuleId) return;
    const target = (part.componentPath && parseComponentPath(part.componentPath))
      || { instanceIds: [], componentId: part.componentId };
    const moduleId = await resolveCrossProbeModule(topModuleId, target.instanceIds, async (id) => {
      const cached = hierarchyNavigation.moduleCache[id];
      if (cached) return cached.instances;
      const response = await fetch(`/api/v1/projects/${projectId}/modules/${encodeURIComponent(id)}`);
      return response.ok ? ((await response.json()) as SchematicModuleDto).instances ?? [] : null;
    });
    if (!moduleId) return;
    hierarchyNavigation.setActiveModuleId(moduleId);
    setSchematicFocus({ moduleId, componentId: target.componentId, nonce: Date.now() });
    setActivePage('schematic');
  }
  // Cross-probe, schematic → PCB: every placed part drawn by the selected
  // components on this sheet (a module placed twice has two of each).
  const [pcbFocus, setPcbFocus] = useState<{ partIds: string[]; items?: Array<{ kind: 'trace' | 'via'; id: string }>; nonce: number } | null>(null);
  const reviewFocus=review?.focus;
  const switchModule=hierarchyNavigation.setActiveModuleId;
  useEffect(()=>{
    if(!reviewFocus||!project||!hierarchyNavigation.hierarchy)return;
    const {moduleId,componentId,partId,nonce}=reviewFocus;
    if(activePage==='schematic'){
      switchModule(moduleId);
      if(componentId)setSchematicFocus({moduleId,componentId,nonce});
    }else if(activePage==='pcb'&&partId)setPcbFocus({partIds:[partId],nonce});
  },[reviewFocus,activePage,project?.id,hierarchyNavigation.hierarchy,switchModule]);
  function focusActivity(targets: ActivityTarget[]) {
    const board = targets.filter((t) => ['part', 'trace', 'via'].includes(t.kind));
    if (board.length) {
      setPcbFocus({ partIds: board.filter((t) => t.kind === 'part').map((t) => t.id), items: board.filter((t): t is ActivityTarget & { kind: 'trace' | 'via' } => t.kind === 'trace' || t.kind === 'via').map((t) => ({ kind: t.kind, id: t.id })), nonce: Date.now() });
      setActivePage('pcb');
    } else {
      const part = targets.find((t) => t.kind === 'component' && t.module_id);
      if (!part?.module_id) return;
      hierarchyNavigation.setActiveModuleId(part.module_id);
      setSchematicFocus({ moduleId: part.module_id, componentId: part.id, nonce: Date.now() });
      setActivePage('schematic');
    }
  }
  async function showInPcb() {
    const topModuleId = hierarchyNavigation.hierarchy?.top_module_id;
    const selection = schematic.selectedComponentIds.length > 0
      ? schematic.selectedComponentIds
      : schematic.selectedComponentId ? [schematic.selectedComponentId] : [];
    // Instance keys are `<component id>#<n>`; module boxes are not parts.
    const componentIds = new Set(selection
      .filter((key) => !key.startsWith('module-instance:'))
      .map(physicalComponentId));
    if (!topModuleId || !activeModuleId || componentIds.size === 0) return;
    const loadInstances = async (id: string) => {
      const cached = hierarchyNavigation.moduleCache[id];
      if (cached) return cached.instances;
      const response = await fetch(`/api/v1/projects/${projectId}/modules/${encodeURIComponent(id)}`);
      return response.ok ? ((await response.json()) as SchematicModuleDto).instances ?? [] : null;
    };
    const partIds: string[] = [];
    for (const part of project?.board?.parts ?? []) {
      const target = (part.component_path && parseComponentPath(part.component_path))
        || { instanceIds: [], componentId: part.component_id };
      if (!componentIds.has(target.componentId)) continue;
      if (await resolveCrossProbeModule(topModuleId, target.instanceIds, loadInstances) === activeModuleId) {
        partIds.push(part.id);
      }
    }
    if (partIds.length === 0) {
      setStatus(uiText('ui.this_component_has_not_been_placed_on'));
      return;
    }
    setPcbFocus({ partIds, nonce: Date.now() });
    setActivePage('pcb');
  }

  // Hand the request over only once the sheet shown is the target's, so it is
  // never matched against the components of the sheet being left.
  const schematicFocusReady = schematicFocus
    && activeModuleId === schematicFocus.moduleId
    && (schematicFocus.moduleId === hierarchyNavigation.hierarchy?.top_module_id
      || hierarchyNavigation.activeModule?.id === schematicFocus.moduleId)
    ? schematicFocus
    : null;

  const schematicProject = useMemo(
    () => projectForActiveModule(project, hierarchyNavigation.activeModule, childModuleActive),
    [project, hierarchyNavigation.activeModule, childModuleActive],
  );

  const schematic = useSchematicController({
    sheetVisible: activePage === 'schematic',
    projectId,
    stateScopeKey: activeModuleId ?? projectId,
    canEditLayout,
    canEditCircuit,
    circuitModuleId: childModuleActive ? activeModuleId : null,
    canonicalModule: childModuleActive ? hierarchyNavigation.activeModule : null,
    onChildCircuitCommitted: hierarchyNavigation.refresh,
    layoutEndpoint: layoutEndpoint ?? undefined,
    moduleInstanceIds: hierarchyNavigation.activeModule?.instances.map((instance) => instance.id) ?? [],
    moduleParentId: hierarchyNavigation.activeModule?.id ?? null,
    project: schematicProject,
    componentCount,
    setProject,
    ensureProjectExists,
    setBusy,
    setStatus,
  });

  // Share what is selected with an AI agent (MCP `get_selection`). The PCB
  // canvas owns its selection and reports it up; it is gone once the PCB is.
  const [pcbSelection, setPcbSelection] = useState<{ items: SharedSelectionItem[]; activeSide: 'front' | 'back' | null }>({ items: [], activeSide: null });
  const onPcbSelectionChange = useCallback(
    (items: SharedSelectionItem[], activeSide: 'front' | 'back' | null) => setPcbSelection({ items, activeSide }),
    [],
  );
  useEffect(() => {
    if (activePage !== 'pcb' && activePage !== 'analysis') setPcbSelection({ items: [], activeSide: null });
  }, [activePage]);
  const schematicSelectionKeys = schematic.selectedComponentIds.length > 0
    ? schematic.selectedComponentIds
    : schematic.selectedComponentId ? [schematic.selectedComponentId] : [];
  const sharedSelection: SharedSelection | null = (activePage === 'pcb' || activePage === 'analysis')
    ? { view: 'pcb', items: pcbSelection.items, activeSide: pcbSelection.activeSide }
    : activePage === 'schematic'
      ? { view: 'schematic', moduleId: activeModuleId, items: schematicSelectionItems(schematicSelectionKeys) }
      : null;
  useSharedSelection(projectId, sharedSelection, !readOnly);

  async function placeModuleInstance(
    draft: ModulePlacementDraft,
    at: SchematicPoint & { width?: number; height?: number },
    options?: { openAfterCreate?: boolean },
  ): Promise<boolean> {
    const placed = await schematic.createModuleAndPlaceInstance(draft, at);
    if (placed) {
      hierarchyNavigation.refresh();
      if (options?.openAfterCreate) {
        hierarchyNavigation.setActiveModuleId(draft.moduleId);
      }
    }
    return placed;
  }


  useDeleteShortcut({
    enabled: (activePage === 'schematic' && canEditCircuit) || (activePage === 'pcb' && !readOnly),
    onDelete: () => {
      if (activePage === 'pcb') {
        pcbDeleteHandlerRef.current?.();
        return;
      }
      // The sheet gets first refusal: only it knows whether a label is
      // selected.
      if (schematicDeleteHandlerRef.current?.()) {
        return;
      }
      if (schematic.deleteSelectedNetLine()) {
        return;
      }
      void schematic.deleteSelectedComponent();
    },
  });

  const schematicShowInPcbKey = useKeyBinding('schematic.showInPcb');
  useKeyShortcut({
    enabled: activePage === 'schematic'
      && (schematic.selectedComponentIds.length > 0 || schematic.selectedComponentId !== null),
    key: schematicShowInPcbKey,
    onTrigger: () => { void showInPcb(); },
  });

  const schematicRotateKey = useKeyBinding('schematic.rotate');
  useKeyShortcut({
    enabled: activePage === 'schematic' && canEditCircuit,
    key: schematicRotateKey,
    onTrigger: () => {
      schematic.rotateSelectedComponent(90);
    },
  });

  useUndoRedoShortcut({
    enabled: activePage === 'schematic' && canEditLayout,
    onUndo: () => {
      void schematic.undo();
    },
    onRedo: () => {
      void schematic.redo();
    },
  });

  // Circuit simulations an agent asked for are computed in this tab.
  const agentSimulations = useEditorSimulationCount();
  const libraryEditorActive = activePage === 'symbol-library' || activePage === 'footprint-library';
  const fullHeightEditorActive = activePage === 'schematic' || activePage === 'pcb' || activePage === 'analysis' || libraryEditorActive;

  const handleReloadAll = useCallback(() => {
    void reloadProject();
    void reloadSummary();
  }, [reloadProject, reloadSummary]);

  const cloudSync = useCloudProjectSync({
    projectId,
    project,
    onRemotePulled: async () => {
      await reloadProject();
      await reloadSummary();
    },
    onStatusMessage: (message) => setStatus(message),
  });

  const handleExit = useCallback(() => {
    void cloudSync.flushBeforeExit().finally(() => onExit());
  }, [cloudSync, onExit]);

  const cloudSyncSlot = (() => {
    if (!cloudSync.desktop) return null;
    if (!cloudSync.connected && !cloudSync.linked) return null;
    if (!cloudSync.linked) {
      return (
        <button
          type="button"
          className="project-cloud-sync-pill is-unlinked"
          disabled={cloudSync.syncState === 'syncing'}
          onClick={() => void cloudSync.saveToCloud()}
          title={uiText('ui.save_to_my_cloud_and_enable_automatic')}
        >
          <WorkspaceIcon name="upload" size={13} />
          <span>{cloudSync.syncState === 'syncing' ? uiText('ui.saving') : uiText('ui.sync_to_cloud')}</span>
        </button>
      );
    }
    const label =
      cloudSync.syncState === 'syncing' ? uiText('ui.syncing')
      : cloudSync.syncState === 'checking' ? uiText('ui.checking_3')
      : cloudSync.syncState === 'synced' ? uiText('ui.cloud_synced_2')
      : cloudSync.syncState === 'local-ahead' ? uiText('ui.unsynced_edits')
      : cloudSync.syncState === 'remote-ahead' ? uiText('ui.cloud_update_available')
      : cloudSync.syncState === 'conflict' ? uiText('ui.resolve_sync_conflict')
      : cloudSync.syncState === 'remote-missing' ? uiText('ui.cloud_copy_deleted')
      : cloudSync.syncState === 'offline' ? uiText('ui.offline')
      : uiText('ui.sync_error_retry');
    const syncTime = cloudSync.lastSyncedAt
      ? new Intl.DateTimeFormat(uiText('ui.en_us'), { hour: '2-digit', minute: '2-digit', second: '2-digit' }).format(cloudSync.lastSyncedAt)
      : '';
    const title = describeError(cloudSync.errorMessage)
      || (cloudSync.syncState === 'conflict'
        ? uiText('ui.both_this_pc_and_cloud_changed_click')
        : `${label}${syncTime ? ` (${syncTime})` : ''} · ${uiText('ui.click_to_sync_now')}`);
    return (
      <div className="project-cloud-sync-row">
        <button
          type="button"
          className={`project-cloud-sync-pill is-${cloudSync.syncState}`}
          disabled={cloudSync.syncState === 'syncing' || cloudSync.syncState === 'checking' || cloudSync.syncState === 'remote-missing'}
          onClick={() => {
            if (cloudSync.syncState === 'conflict') {
              cloudSync.setConflictOpen(true);
            } else {
              void cloudSync.syncNow();
            }
          }}
          title={title}
        >
          <span className="project-cloud-sync-dot" aria-hidden="true" />
          <span>{label}</span>
        </button>
        {cloudSync.remoteId ? (
          <button
            type="button"
            className="project-cloud-web-btn"
            onClick={() => void cloudSync.openInWeb()}
            title={uiText('ui.open_in_web_2')}
            aria-label={uiText('ui.open_in_web_2')}
          >
            <WorkspaceIcon name="globe" size={13} />
          </button>
        ) : null}
      </div>
    );
  })();

  return (
    <main className={`app-shell app-shell-with-activity project-workspace ${sidebarCompact ? 'sidebar-compact' : ''} ${activityExpanded ? '' : 'activity-closed'} ${libraryEditorActive ? 'app-shell-library' : ''}`}>
      {infoOpen&&!readOnly&&<ProjectSettings id={projectId} onSaved={infoSaved} onClose={()=>setInfoOpen(false)}/>}
      <ProjectSidebar onSaved={infoSaved} onInfo={()=>setInfoOpen(true)} accountAction={accountAction} compact={sidebarCompact} onToggleCompact={() => setSidebarCompact((compact) => !compact)} name={projectName} summary={summary}
        cloudSyncSlot={cloudSyncSlot}
        onExit={handleExit} onOpenSettings={() => setShowSettings(true)}>
        <p className="project-view-mode" role="status">{summary ? readOnly ? uiText('ui.read_only') : uiText('ui.editable') : summaryError ? uiText('ui.access_could_not_be_verified_read_only') : uiText('ui.checking_access')}</p>
        {readOnly ? readOnlyAction?.(projectId, summary) : null}
        {agentSimulations > 0 ? <p className="project-view-mode" role="status">{uiText('ui.running_ai_circuit_simulation_here')}</p> : null}
        {review ? <nav className="project-page-nav project-light" aria-label={uiText('ui.pages')}>
          {(['schematic','pcb'] as const).map(page=><button key={page} type="button"
            aria-current={page===activePage?'page':undefined} className={'project-page-link '+(page===activePage?'is-active':'')}
            onClick={()=>setActivePage(page)}>{page==='pcb'?'PCB':uiText('ui.schematic')}</button>)}
        </nav>:<ProjectNavigation readOnly={readOnly} activePage={activePage} onSelectPage={setActivePage} />}
      </ProjectSidebar>
      <section className={`main-area ${fullHeightEditorActive ? 'main-area-schematic' : ''} ${libraryEditorActive ? 'main-area-library' : ''}`}>
        <div className={`main-content ${fullHeightEditorActive ? 'main-content-schematic' : ''} ${libraryEditorActive ? 'main-content-library' : ''}`}>
          {guest && !project && (loadErrorStatus === 404 || loadErrorStatus === 401) ? (
            <section className="panel" role="alert">
              <p>{uiText('ui.project_not_found_or_login_required')}</p>
              <div style={{ display: 'flex', gap: '8px', marginTop: '12px' }}>
                <button
                  type="button"
                  onClick={() => onRequireAuth?.({ next: `${window.location.pathname}${window.location.search}` })}
                >
                  {uiText('ui.sign_in')}
                </button>
                <button type="button" onClick={handleExit}>{uiText('ui.back_to_projects')}</button>
              </div>
            </section>
          ) : null}
          {readOnly && editingPage ? <p className="panel">{uiText('ui.edit_access_is_required_for_this_view')}</p> : null}
          {activePage === 'main' ? (
            <ProjectOverview
              onInfo={() => setInfoOpen(true)}
              project={project}
              projectId={projectId}
              summary={summary}
              summaryError={summaryError}
              liveSync={liveSync}
              status={status}
              busy={busy}
              onLiveSync={setLiveSync}
              onReload={handleReloadAll}
              onSelectPage={setActivePage}
              guest={guest}
              headerAction={readOnly && summary?.visibility === 'public' ? readOnlyAction?.(projectId, summary) : null}
            >
              {project?.import_report ? <ImportReport report={project.import_report} projectId={readOnly ? undefined : projectId} onUpdated={reloadProject} artwork={{ texts: project.board.texts?.length ?? 0, maskGraphics: project.board.mask_graphics?.length ?? 0, zones: project.board.imported_zone_fills?.zones.length ?? 0, holes: project.board.imported_zone_fills?.zones.reduce((n,z)=>n+z.regions.reduce((m,r)=>m+r.holes.length,0),0) ?? 0 }} zoneSettings={project.board.imported_zone_fills?.zones.map((zone)=>{const placed=project.board.zones?.find((z)=>z.id===zone.zone_id);return {id:zone.zone_id,net:placed?.net_name??'',layer:placed?.layer??'',priority:zone.priority,connection:zone.pad_connection,gap:zone.thermal_gap,spoke:zone.spoke_width,minimum:zone.min_thickness};})} /> : null}
            </ProjectOverview>
          ) : null}
          {activePage === 'versions' ? <div className="project-version-page project-light"><ProjectVersions readOnly={readOnly} guest={guest} onRequireAuth={onRequireAuth} projectId={projectId} /></div> : null}

          {activePage === 'bom' ? (
            <BomPage
              readOnly={readOnly}
              guest={guest}
              onRequireAuth={onRequireAuth}
              key={projectId}
              projectId={projectId}
              exports={[
                { label: 'BOM CSV', run: () => exportBomCsv(projectId, uiText, outputName(projectId,project?.name,project?.info)), disabled: componentCount === 0 },
                { label: uiText('ui.netlist'), run: () => exportNetlist(projectId, uiText), disabled: componentCount === 0 },
                { label: 'Gerber', run: () => exportGerbers(projectId, uiText), disabled: componentCount === 0 },
              ]}
            />
          ) : null}

          {activePage === 'schematic' ? (
            <SchematicWorkspace
              projectId={projectId}
              focusRequest={schematicFocusReady}
              onFocusHandled={() => setSchematicFocus(null)}
              onShowComponentPath={(componentPath, refdes) => void showInSchematic({ componentId: '', componentPath, refdes })}
              hierarchy={hierarchyNavigation.hierarchy}
              activeModuleId={activeModuleId}
              activeModule={hierarchyNavigation.activeModule}
              moduleCache={hierarchyNavigation.moduleCache}
              onSelectModule={hierarchyNavigation.setActiveModuleId}
              placingModule={null}
              onPlaceModuleInstance={placeModuleInstance}
              onCancelPlacingModule={() => {}}
              onRemoveModule={(moduleId) => { void removeModule(moduleId); }}
              onRenameModule={updateModule}
              onUpdateModulePort={updateModulePort}
              onUndo={() => { void schematic.undo(); }}
              onRedo={() => { void schematic.redo(); }}
              onRegisterDeleteHandler={(handler) => {
                schematicDeleteHandlerRef.current = handler;
              }}
              canEditLayout={canEditLayout}
              canEditCircuit={canEditCircuit}
              layoutEndpoint={layoutEndpoint}
              busy={busy}
              loadingLibrary={schematic.loadingLibrary}
              status={status}
              project={schematicProject}
              componentPositions={schematic.componentPositions}
              componentRotations={schematic.componentRotations}
              instancePositions={schematic.instancePositions}
              selectedComponentId={schematic.selectedComponentId}
              selectedComponentIds={schematic.selectedComponentIds}
              selectedPins={schematic.selectedPins}
              selectedNetLineKey={schematic.selectedNetLineKey}
              schematicNetLines={schematic.schematicNetLines}
              symbolOf={schematic.sheet.symbolOf}
              sheetWires={schematic.sheet.wires}
              sheetJunctions={schematic.sheet.junctions}
              sheetAnnotationContacts={schematic.sheet.annotationContacts}
              sheetLabels={schematic.sheet.netLabels}
              sheetPinAnchors={schematic.sheet.pinAnchors}
              hierarchySheet={schematic.sheet.hierarchy}
              showAddPartsOverlay={schematic.showAddPartsOverlay}
              availableFootprints={schematic.availableFootprints}
              availableSymbols={schematic.availableSymbols}
              symbolGraphics={schematic.symbolGraphics}
              symbolGraphicsVersion={schematic.symbolGraphicsVersion}
              symbolIndex={schematic.symbolIndex}
              symbolIndexState={schematic.indexState}
              onNudgeSelected={(dx, dy) => schematic.nudgeSelected(dx, dy)}
              onMoveGroup={schematic.moveGroup}
              onMoveComponent={(id, x, y) => schematic.moveComponentTo(id, x, y)}
              onMoveModuleInstance={(id, x, y, size) => schematic.moveModuleInstanceTo(id, x, y, size)}
              onBeginComponentDrag={() => schematic.beginComponentDrag()}
              onEndComponentDrag={() => schematic.endComponentDrag()}
              onLayoutPersisted={schematic.notifySheetChanged}
              onBeginLayoutChange={() => schematic.pushLayoutHistory()}
              onRegisterLayoutHistoryAdapter={schematic.registerLayoutHistoryAdapter}
              onSymbolUnitsApplied={schematic.applySymbolUnitsProject}
              onFlushForSymbolUnits={schematic.flushForSymbolUnits}
              onTogglePinSelection={schematic.togglePinSelection}
              onClearSelectedPins={schematic.clearSelectedPins}
              onLabelPin={(pin, name) => schematic.labelPin(pin, name)}
              onPlaceSchematicLabel={(name, at, pin) => schematic.placeSchematicLabel(name, at, pin)}
              onPlaceHierarchicalLabel={(name, at, pin) => schematic.placeHierarchicalLabel(name, at, pin)}
              onReconnectLabel={(oldPin, newPin, name) => schematic.reconnectLabelPin(oldPin, newPin, name)}
              netNameOfPin={(pin) => schematic.findNetNameForPin(pin)}
              onAddSchematicWire={(points) => {
                return schematic.addSchematicWire(points);
              }}
              onEditSchematicWire={(wireId, intent) => schematic.editSchematicWire(wireId, intent)}
              onDeleteComponent={(id) => {
                void schematic.deleteComponentById(id);
              }}
              onDeleteNetLine={(key) => {
                schematic.deleteNetLineByKey(key);
              }}
              onSelectComponent={schematic.setSelectedComponentId}
              onSelectComponents={schematic.setSelectedComponentIds}
              onSelectNetLine={schematic.setSelectedNetLineKey}
              onOpenAddParts={() => schematic.setShowAddPartsOverlay(true)}
              onSearchSymbols={schematic.searchSymbols}
              onCloseAddParts={() => schematic.setShowAddPartsOverlay(false)}
              onPlaceSymbolGraphic={(symbolKey, at) => {
                void schematic.placeSymbolGraphicToSchematic(symbolKey, at);
              }}
              onEnsureSymbolGraphic={(symbolKey) => schematic.ensureSymbolGraphic(symbolKey)}
              onSearchKicadFootprints={(query) => {
                void schematic.searchKicadFootprints(query);
              }}
              onAssignFootprint={(componentId, footprintRef) => {
                void schematic.assignFootprintToComponent(componentId, footprintRef);
              }}
              onAssignFootprintToComponents={(componentIds, footprintRef) => {
                void schematic.assignFootprintToComponents(componentIds, footprintRef);
              }}
              onToggleNoConnect={(pin) => schematic.toggleNoConnect(pin)}
              staleValueFixes={schematic.staleValueFixes}
              onApplyStaleValueFixes={() => schematic.applyStaleValueFixes()}
              onUpdateComponentProperties={(componentId, changes) => schematic.updateComponentProperties(componentId, changes)}
              onAssignSymbol={(componentId, symbolRef) => {
                void schematic.assignSymbolToComponent(componentId, symbolRef);
              }}
            />
          ) : null}

          {activePage === 'pcb' || (activePage === 'analysis' && !readOnly) ? (
            <PcbWorkspace
              readOnly={readOnly}
              guest={guest}
              onRequireAuth={onRequireAuth}
              mode={activePage === 'analysis' ? 'analysis' : 'edit'}
              analysisViewRequest={analysisView.request}
              onAnalysisViewHandled={analysisView.handled}
              onEditBoard={() => setActivePage('pcb')}
              projectId={projectId}
              project={project}
              libraryParts={schematic.libraryParts}
              setProject={(next) => setProject(next as ProjectDto)}
              onReadyDelete={(callback) => {
                pcbDeleteHandlerRef.current = callback;
              }}
              onShowInSchematic={(part) => { void showInSchematic(part); }}
              focusRequest={pcbFocus}
              onFocusHandled={() => setPcbFocus(null)}
              onSelectionChange={onPcbSelectionChange}
            />
          ) : null}

          {!readOnly && activePage === 'symbol-library' ? <LibraryEditor projectId={projectId} kind="symbols" /> : null}
          {!readOnly && activePage === 'footprint-library' ? <LibraryEditor projectId={projectId} kind="footprints" /> : null}
        </div>
      </section>

      {!guest ? (
        <ProjectActivity readOnly={readOnly} projectId={projectId} onProjectChanged={reloadProject} onFocus={focusActivity} expanded={activityExpanded} onExpandedChange={setActivityExpanded} />
      ) : null}
      {showSettings ? (
        <EditorSettingsModal
          projectSync={{ status, busy, onReload: handleReloadAll }}
          onClose={() => setShowSettings(false)}
        />
      ) : null}
      {cloudSync.conflictOpen ? (
        <WorkspaceDialog
          title={uiText('ui.cloud_sync_conflict')}
          busy={cloudSync.resolving}
          onClose={() => cloudSync.setConflictOpen(false)}
        >
          <div className="cloud-conflict-dialog">
            <p>
              {uiText('ui.both_this_pc_and_the_cloud_version')}
            </p>
            {cloudSync.errorMessage ? <p className="editor-settings-error" role="alert">{describeError(cloudSync.errorMessage)}</p> : null}
            <div className="cloud-conflict-actions">
              <button
                type="button"
                className="cloud-conflict-primary"
                disabled={cloudSync.resolving}
                onClick={() => void cloudSync.resolveConflict('keep-local')}
              >
                <strong>{uiText('ui.keep_this_pc_version_overwrite_cloud')}</strong>
                <small>{uiText('ui.push_your_current_local_edits_to_the')}</small>
              </button>
              <button
                type="button"
                className="ws-secondary"
                disabled={cloudSync.resolving}
                onClick={() => void cloudSync.resolveConflict('save-copy')}
              >
                <strong>{uiText('ui.save_local_copy_pull_cloud_latest')}</strong>
                <small>{uiText('ui.recommended_if_you_want_to_keep_both')}</small>
              </button>
              <button
                type="button"
                className="ws-secondary"
                disabled={cloudSync.resolving}
                onClick={() => void cloudSync.resolveConflict('keep-remote')}
              >
                <strong>{uiText('ui.use_cloud_version_discard_local_edits')}</strong>
                <small>{uiText('ui.replace_local_changes_with_the_cloud_version')}</small>
              </button>
            </div>
          </div>
        </WorkspaceDialog>
      ) : null}
    </main>
  );
}
