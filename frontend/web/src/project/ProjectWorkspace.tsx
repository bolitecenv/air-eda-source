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
import { exportBomCsv, exportNetlist, exportGerbers } from './projectExports';
import { ProjectSidebar } from './ProjectSidebar';
import { ProjectOverview } from './ProjectOverview';
import { EditorSettingsModal } from './EditorSettingsModal';
import { WorkspaceDialog } from './WorkspaceDialog';
import { WorkspaceIcon } from './WorkspaceIcon';
import { useCloudProjectSync } from './useCloudProjectSync';
import { useProjectSummary } from './useProjectSummary';
import '../styles/project-workspace.css';

type ProjectWorkspaceProps = {
  accountAction?: ReactNode;
  projectId: string;
  onExit: () => void;
};

export function ProjectWorkspace({ projectId, onExit, accountAction }: ProjectWorkspaceProps) {
  useWorkspaceTheme();
  const uiText = useText();
  const hierarchyNavigation = useHierarchyNavigation(projectId);
  const { project, setProject, liveSync, setLiveSync, status, setStatus, busy, setBusy, ensureProjectExists, reloadProject } = useProjectSession(projectId, hierarchyNavigation.refresh);
  const { summary, error: summaryError, reload: reloadSummary } = useProjectSummary(projectId);
  const readOnly = summary?.can_edit !== true;
  const [sidebarCompact, setSidebarCompact] = useState(false);
  const [activityExpanded, setActivityExpanded] = useActivityTimelinePreference();
  const [activePage, setActivePage] = useState<NavPage>(() => {
    const view = new URLSearchParams(window.location.search).get('view');
    return view && Object.prototype.hasOwnProperty.call(PAGE_TITLES, view) ? view as NavPage : 'main';
  });
  useEffect(() => {
    const url = new URL(window.location.href);
    if (activePage === 'main') url.searchParams.delete('view');
    else url.searchParams.set('view', activePage);
    window.history.replaceState(null, '', url);
  }, [activePage]);
  const editingPage = activePage === 'analysis' || activePage === 'symbol-library' || activePage === 'footprint-library';
  const analysisView = useAnalysisViewRequest(projectId);
  useEffect(() => { if (analysisView.request && !readOnly) setActivePage('analysis'); }, [analysisView.request?.id, readOnly]);
  const pcbDeleteHandlerRef = useRef<(() => void) | null>(null);
  const schematicDeleteHandlerRef = useRef<(() => boolean) | null>(null);
  const [showSettings, setShowSettings] = useState(false);
  const [showCreateModule, setShowCreateModule] = useState(false);
  const [newModuleName, setNewModuleName] = useState('');
  /// A module create request waiting for a spot on the sheet, carried on the
  /// cursor the same way a part taken from the library is. Nothing is created
  /// on the backend until it is dropped.
  const [pendingModulePlacement, setPendingModulePlacement] = useState<ModulePlacementDraft | null>(null);

  const componentCount = useMemo(() => project?.schematic.components.length ?? 0, [project]);
  const projectName = project?.name && project.name !== 'AIR-eda demo project' ? project.name : projectId;

  const activeModuleId = hierarchyNavigation.activeModuleId ?? hierarchyNavigation.hierarchy?.top_module_id ?? null;
  const { moduleError, setModuleError, removeModule, applyModuleOperation } = useModuleOperations({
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
      setStatus(uiText('この部品はまだ PCB に配置されていません', 'This component has not been placed on the PCB yet'));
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

  async function createEmptyModule() {
    const name = newModuleName.trim();
    if (!name) {
      setStatus(uiText('モジュール名を入力してください', 'Enter a module name'));
      return;
    }
    // IDs and first interface version are internal identity, not information
    // an operator should have to invent before they can start drawing.
    const moduleId = `module-${Date.now().toString(36)}`;
    const instanceNumber = (hierarchyNavigation.hierarchy?.instances.length ?? 0) + 1;
    // Keep the existing create-and-place workflow: the next sheet click gives
    // the block a location, while every identifier is generated for the user.
    setPendingModulePlacement({
      moduleId,
      moduleName: name,
      description: null,
      instanceId: `inst-${moduleId}`,
      refdes: `M${instanceNumber}`,
    });
    setNewModuleName('');
    setShowCreateModule(false);
    setStatus(uiText(`モジュールを配置します: ${name}`, `Place module: ${name}`));
  }

  function placeModuleInstance(draft: ModulePlacementDraft, at: SchematicPoint) {
    void schematic.createModuleAndPlaceInstance(draft, at).then((placed) => {
      if (placed) {
        hierarchyNavigation.refresh();
      }
    });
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
          title={uiText('このプロジェクトをマイクラウドへ保存して自動同期を開始します', 'Save to My Cloud and enable automatic sync')}
        >
          <WorkspaceIcon name="upload" size={13} />
          <span>{cloudSync.syncState === 'syncing' ? uiText('保存中…', 'Saving…') : uiText('クラウドへ同期', 'Sync to Cloud')}</span>
        </button>
      );
    }
    const label =
      cloudSync.syncState === 'syncing' ? uiText('同期中…', 'Syncing…')
      : cloudSync.syncState === 'checking' ? uiText('同期確認中…', 'Checking…')
      : cloudSync.syncState === 'synced' ? uiText('クラウド同期済み', 'Cloud synced')
      : cloudSync.syncState === 'local-ahead' ? uiText('未送信の変更あり', 'Unsynced edits')
      : cloudSync.syncState === 'remote-ahead' ? uiText('クラウドに更新あり', 'Cloud update available')
      : cloudSync.syncState === 'conflict' ? uiText('同期の競合を確認', 'Resolve sync conflict')
      : cloudSync.syncState === 'remote-missing' ? uiText('クラウド側が削除済み', 'Cloud copy deleted')
      : cloudSync.syncState === 'offline' ? uiText('オフライン', 'Offline')
      : uiText('同期エラー（再試行）', 'Sync error (retry)');
    const syncTime = cloudSync.lastSyncedAt
      ? new Intl.DateTimeFormat('ja-JP', { hour: '2-digit', minute: '2-digit', second: '2-digit' }).format(cloudSync.lastSyncedAt)
      : '';
    const title = cloudSync.errorMessage
      || (cloudSync.syncState === 'conflict'
        ? uiText('この PC とクラウドの両方で変更があります。クリックして解決方法を選んでください。', 'Both this PC and cloud changed. Click to resolve.')
        : `${label}${syncTime ? ` (${syncTime})` : ''} · ${uiText('クリックで今すぐ同期', 'Click to sync now')}`);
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
            title={uiText('クラウド（Web）で開く', 'Open in Web')}
            aria-label={uiText('クラウド（Web）で開く', 'Open in Web')}
          >
            <WorkspaceIcon name="globe" size={13} />
          </button>
        ) : null}
      </div>
    );
  })();

  return (
    <main className={`app-shell app-shell-with-activity project-workspace ${sidebarCompact ? 'sidebar-compact' : ''} ${activityExpanded ? '' : 'activity-closed'} ${libraryEditorActive ? 'app-shell-library' : ''}`}>
      <ProjectSidebar accountAction={accountAction} compact={sidebarCompact} onToggleCompact={() => setSidebarCompact((compact) => !compact)} name={projectName} summary={summary}
        cloudSyncSlot={cloudSyncSlot}
        onExit={handleExit} onOpenSettings={() => setShowSettings(true)}>
        <p className="project-view-mode" role="status">{summary ? readOnly ? uiText('閲覧のみ', 'Read only') : uiText('編集可能', 'Editable') : summaryError ? uiText('権限を確認できません（閲覧のみ）', 'Access could not be verified (read only)') : uiText('権限を確認中…', 'Checking access…')}</p>
        {agentSimulations > 0 ? <p className="project-view-mode" role="status">{uiText('AIの回路シミュレーションをこの画面で計算中', 'Running AI circuit simulation here')}</p> : null}
        <ProjectNavigation readOnly={readOnly} activePage={activePage} onSelectPage={setActivePage} />
      </ProjectSidebar>
      <section className={`main-area ${fullHeightEditorActive ? 'main-area-schematic' : ''} ${libraryEditorActive ? 'main-area-library' : ''}`}>
        <div className={`main-content ${fullHeightEditorActive ? 'main-content-schematic' : ''} ${libraryEditorActive ? 'main-content-library' : ''}`}>
          {readOnly && editingPage ? <p className="panel">{uiText('この画面の操作には編集権限が必要です。回路図・PCB・部品表・保存版は閲覧できます。', 'Edit access is required for this view. You can still view the schematic, PCB, BOM, and saved versions.')}</p> : null}
          {activePage === 'main' ? (
            <ProjectOverview project={project} projectId={projectId} summary={summary} summaryError={summaryError} liveSync={liveSync} status={status} busy={busy} onLiveSync={setLiveSync} onReload={handleReloadAll} onSelectPage={setActivePage}>
              {project?.import_report ? <ImportReport report={project.import_report} projectId={readOnly ? undefined : projectId} onUpdated={reloadProject} artwork={{ texts: project.board.texts?.length ?? 0, maskGraphics: project.board.mask_graphics?.length ?? 0, zones: project.board.imported_zone_fills?.zones.length ?? 0, holes: project.board.imported_zone_fills?.zones.reduce((n,z)=>n+z.regions.reduce((m,r)=>m+r.holes.length,0),0) ?? 0 }} zoneSettings={project.board.imported_zone_fills?.zones.map((zone)=>{const placed=project.board.zones?.find((z)=>z.id===zone.zone_id);return {id:zone.zone_id,net:placed?.net_name??'',layer:placed?.layer??'',priority:zone.priority,connection:zone.pad_connection,gap:zone.thermal_gap,spoke:zone.spoke_width,minimum:zone.min_thickness};})} /> : null}
            </ProjectOverview>
          ) : null}
          {activePage === 'versions' ? <div className="project-version-page project-light"><ProjectVersions readOnly={readOnly} projectId={projectId} /></div> : null}

          {activePage === 'bom' ? (
            <BomPage
              readOnly={readOnly}
              key={projectId}
              projectId={projectId}
              exports={[
                { label: 'BOM CSV', run: () => exportBomCsv(projectId), disabled: componentCount === 0 },
                { label: uiText('ネットリスト', 'Netlist'), run: () => exportNetlist(projectId), disabled: componentCount === 0 },
                { label: 'Gerber', run: () => exportGerbers(projectId), disabled: componentCount === 0 },
              ]}
            />
          ) : null}

          {activePage === 'schematic' ? (
            <>
            {showCreateModule ? (
              <div className="overlay-backdrop" onClick={() => setShowCreateModule(false)}>
                <div className="overlay-panel" onClick={(event) => event.stopPropagation()}>
                  <div className="overlay-header"><h3>Create Module</h3></div>
                  <div className="overlay-content controls control-grid">
                    <label>Name<input autoFocus value={newModuleName} onChange={(event) => setNewModuleName(event.target.value)} /></label>
                    <div className="actions"><button type="button" onClick={() => void createEmptyModule()} disabled={busy}>Place on Sheet</button><button type="button" onClick={() => setShowCreateModule(false)}>Cancel</button></div>
                    <p className="hint">{uiText('ID と初期設定は自動で作成されます。続けてシート上をクリックして配置してください。', 'ID and initial settings are created automatically. Click the sheet to place it.')}</p>
                  </div>
                </div>
              </div>
            ) : null}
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
              onCreateModule={() => {
                setNewModuleName('');
                setShowCreateModule(true);
              }}
              placingModule={pendingModulePlacement}
              onPlaceModuleInstance={placeModuleInstance}
              onCancelPlacingModule={() => setPendingModulePlacement(null)}
              onRemoveModule={(moduleId) => { void removeModule(moduleId); }}
              moduleError={moduleError}
              onDismissModuleError={() => setModuleError(null)}
              onRenameModule={(moduleId, name) => {
                void applyModuleOperation(
                  { op: 'update_module', module_id: moduleId, name, description: null },
                  `rename module ${moduleId}`,
                  uiText(`モジュール名を変更しました: ${name}`, `Renamed module: ${name}`),
                );
              }}
              onAddModulePort={(moduleId, port) => {
                void applyModuleOperation(
                  { op: 'add_module_port', module_id: moduleId, port },
                  `add port ${port.id} to ${moduleId}`,
                  uiText(`ポートを追加しました: ${port.name}`, `Added port: ${port.name}`),
                );
              }}
              onUpdateModulePort={(moduleId, portId, port) => {
                void applyModuleOperation(
                  { op: 'update_module_port', module_id: moduleId, port_id: portId, port },
                  `update port ${portId} in ${moduleId}`,
                  uiText(`ポートを更新しました: ${port.name}`, `Updated port: ${port.name}`),
                );
              }}
              onRemoveModulePort={(moduleId, portId) => {
                void applyModuleOperation(
                  { op: 'remove_module_port', module_id: moduleId, port_id: portId },
                  `remove port ${portId} from ${moduleId}`,
                  uiText(`ポートを削除しました: ${portId}`, `Removed port: ${portId}`),
                );
              }}
              onConnectModulePort={(moduleId, portId, netName) => {
                void applyModuleOperation(
                  {
                    op: 'connect_module_endpoint',
                    module_id: moduleId,
                    net_name: netName,
                    endpoint: { kind: 'module_port', port_id: portId },
                  },
                  `connect port ${portId} to ${netName}`,
                  uiText(`ポートを接続しました: ${portId} → ${netName}`, `Connected port: ${portId} → ${netName}`),
                );
              }}
              onDisconnectModulePort={(moduleId, portId, netName) => {
                void applyModuleOperation(
                  {
                    op: 'disconnect_module_endpoint',
                    module_id: moduleId,
                    net_name: netName,
                    endpoint: { kind: 'module_port', port_id: portId },
                  },
                  `disconnect port ${portId} from ${netName}`,
                  uiText(`ポートを切り離しました: ${portId} ← ${netName}`, `Disconnected port: ${portId} ← ${netName}`),
                );
              }}
              onAcceptInstanceVersion={(parentModuleId, instanceId, version) => {
                void applyModuleOperation(
                  {
                    op: 'accept_module_instance_interface_version',
                    parent_module_id: parentModuleId,
                    instance_id: instanceId,
                    expected_interface_version: version,
                  },
                  `accept interface v${version} for ${instanceId}`,
                  uiText(`インターフェース v${version} を受け入れました: ${instanceId}`, `Accepted interface v${version}: ${instanceId}`),
                );
              }}
              onAddDesignRule={(rule) => {
                void applyModuleOperation(
                  { op: 'update_constraint', rule },
                  `record design rule: ${rule}`,
                  uiText('設計ルールを記録しました', 'Recorded design rule'),
                );
              }}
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
              onMoveModuleInstance={(id, x, y) => schematic.moveModuleInstanceTo(id, x, y)}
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
              onExtractionConfirmed={(nextProject, moduleId) => {
                setProject(nextProject as ProjectDto);
                schematic.setSelectedComponentId(null);
                schematic.setSelectedComponentIds([]);
                schematic.clearSelectedPins();
                hierarchyNavigation.refresh();
                hierarchyNavigation.setActiveModuleId(moduleId);
                setStatus(`Module extracted: ${moduleId}`);
              }}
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
            </>
          ) : null}

          {activePage === 'pcb' || (activePage === 'analysis' && !readOnly) ? (
            <PcbWorkspace
              readOnly={readOnly}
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

      <ProjectActivity readOnly={readOnly} projectId={projectId} onProjectChanged={reloadProject} onFocus={focusActivity} expanded={activityExpanded} onExpandedChange={setActivityExpanded} />
      {showSettings ? (
        <EditorSettingsModal
          projectSync={{ status, busy, onReload: handleReloadAll }}
          onClose={() => setShowSettings(false)}
        />
      ) : null}
      {cloudSync.conflictOpen ? (
        <WorkspaceDialog
          title={uiText('クラウド同期の競合', 'Cloud sync conflict')}
          busy={cloudSync.resolving}
          onClose={() => cloudSync.setConflictOpen(false)}
        >
          <div className="cloud-conflict-dialog">
            <p>
              {uiText(
                'この PC とクラウド（Web）の両方で設計が変更されているため、自動同期を一時停止しました。どちらの版を残すか選んでください。',
                'Both this PC and the cloud version have changes, so automatic sync paused. Choose how to resolve this conflict.',
              )}
            </p>
            {cloudSync.errorMessage ? <p className="editor-settings-error" role="alert">{cloudSync.errorMessage}</p> : null}
            <div className="cloud-conflict-actions">
              <button
                type="button"
                className="cloud-conflict-primary"
                disabled={cloudSync.resolving}
                onClick={() => void cloudSync.resolveConflict('keep-local')}
              >
                <strong>{uiText('この PC の内容でクラウドを更新', 'Keep this PC version (overwrite cloud)')}</strong>
                <small>{uiText('現在開いている設計をクラウドへ反映します。', 'Push your current local edits to the cloud.')}</small>
              </button>
              <button
                type="button"
                className="ws-secondary"
                disabled={cloudSync.resolving}
                onClick={() => void cloudSync.resolveConflict('save-copy')}
              >
                <strong>{uiText('ローカル版を別プロジェクトに退避してクラウド最新版を取り込む', 'Save local copy & pull cloud latest')}</strong>
                <small>{uiText('変更を失わずに両方残したい場合におすすめです。', 'Recommended if you want to keep both versions safely.')}</small>
              </button>
              <button
                type="button"
                className="ws-secondary"
                disabled={cloudSync.resolving}
                onClick={() => void cloudSync.resolveConflict('keep-remote')}
              >
                <strong>{uiText('クラウドの最新版でこの PC を上書き', 'Use cloud version (discard local edits)')}</strong>
                <small>{uiText('この PC の未送信変更を破棄してクラウド版に合わせます。', 'Replace local changes with the cloud version.')}</small>
              </button>
            </div>
          </div>
        </WorkspaceDialog>
      ) : null}
    </main>
  );
}
