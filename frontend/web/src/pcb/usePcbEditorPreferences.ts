import { useCallback, useEffect, useState } from 'react';
import { copperStackup, layerLabel } from './types';
import type {
  PcbLayer,
  PcbLayerId,
  PcbRouteMode,
  PcbSelectionFilter,
  PcbTool,
} from './types';

const DEFAULT_COPPER_LAYERS = 2;

/**
 * The PCB editor keeps view and tool preferences in the browser. Board data is
 * deliberately not part of this hook: parts, copper, and rules are owned by
 * the project board on the server.
 */
export function buildPcbLayers(copperCount: number): PcbLayer[] {
  const count = Math.max(2, Math.min(20, Math.round(copperCount)));
  const copper: PcbLayer[] = copperStackup(count).map((id) => ({
    id,
    label: layerLabel(id),
    visible: true,
  }));
  const fixed: PcbLayer[] = [
    { id: 'board_outline', label: layerLabel('board_outline'), visible: true },
    { id: 'silkscreen', label: layerLabel('silkscreen'), visible: true },
    { id: 'silkscreen_back', label: layerLabel('silkscreen_back'), visible: true },
    { id: 'parts_name', label: layerLabel('parts_name'), visible: true },
    ...(['front_fab', 'back_fab', 'user_comments', 'user_drawings'] as const).map((id) => ({ id, label: layerLabel(id), visible: false })),
  ];
  return [...copper, ...fixed];
}

function normalizeLayerCount(next: number): number {
  return Math.max(2, Math.min(20, Math.round(next) || DEFAULT_COPPER_LAYERS));
}

type StoredPreferences = {
  layerCount?: number;
  layers?: PcbLayer[];
  activeLayer?: PcbLayerId;
  activeTool?: PcbTool;
  routeMode?: PcbRouteMode;
  gridSize?: number;
  gridSnapEnabled?: boolean;
  gridVisible?: boolean;
  autoViaEnabled?: boolean;
  pourEntryMarkers?: boolean;
  solidActivePours?: boolean;
  selectionFilter?: PcbSelectionFilter;
};

export function usePcbEditorPreferences(projectId: string) {
  const storageKey = `air-eda:pcb:${projectId}`;
  const [layerCount, setLayerCountState] = useState<number>(DEFAULT_COPPER_LAYERS);
  const [layers, setLayers] = useState<PcbLayer[]>(() => buildPcbLayers(DEFAULT_COPPER_LAYERS));
  const [activeLayer, setActiveLayer] = useState<PcbLayerId>('front_copper');
  const [activeTool, setActiveTool] = useState<PcbTool>('move');
  const [routeMode, setRouteMode] = useState<PcbRouteMode>('angle45');
  // Working geometry for the next trace or via. The project's design rules seed
  // these on load (see PcbWorkspace); what is kept here is the session override,
  // which is why they are deliberately not part of StoredPreferences.
  const [traceWidth, setTraceWidth] = useState(2.4);
  const [viaDiameter, setViaDiameter] = useState(12);
  const [viaDrill, setViaDrill] = useState(5);
  const [gridSize, setGridSize] = useState(10);
  const [snapGridOverride, setSnapGridOverride] = useState<number | null>(null);
  const [gridSnapEnabled, setGridSnapEnabled] = useState(true);
  const [gridVisible, setGridVisible] = useState(true);
  const [autoViaEnabled, setAutoViaEnabled] = useState(true);
  // Mark trace ends that connect only through a pour, so a track entering
  // its zone does not read as a wire stopping in empty board.
  const [pourEntryMarkers, setPourEntryMarkers] = useState(true);
  // Draw active-layer pours as solid as their tracks, as KiCad shows filled
  // zones, so a track visibly merges into the copper it feeds.
  const [solidActivePours, setSolidActivePours] = useState(false);
  const [selectionFilter, setSelectionFilter] = useState<PcbSelectionFilter>({
    footprints: true,
    tracks: true,
    vias: true,
    graphics: true,
  });
  const [hydratedStorageKey, setHydratedStorageKey] = useState<string | null>(null);

  const setLayerCount = useCallback((next: number) => {
    const count = normalizeLayerCount(next);
    setLayerCountState(count);
    setLayers((previous) => {
      const remembered = new Map(previous.map((layer) => [layer.id, layer.visible]));
      return buildPcbLayers(count).map((layer) => ({
        ...layer,
        visible: remembered.get(layer.id) ?? layer.visible,
      }));
    });
    setActiveLayer((previous) => (
      copperStackup(count).includes(previous) ? previous : 'front_copper'
    ));
  }, []);

  useEffect(() => {
    setHydratedStorageKey(null);
    try {
      const cached = localStorage.getItem(storageKey);
      if (cached) {
        const parsed = JSON.parse(cached) as StoredPreferences;
        if (typeof parsed.layerCount === 'number') {
          const count = normalizeLayerCount(parsed.layerCount);
          setLayerCountState(count);
          const remembered = new Map((parsed.layers ?? []).map((layer) => [layer.id, layer.visible]));
          setLayers(
            buildPcbLayers(count).map((layer) => ({
              ...layer,
              visible: remembered.get(layer.id) ?? layer.visible,
            })),
          );
        } else if (parsed.layers) {
          // Legacy (pre multi-layer) cache: retain only its visibility choices.
          const remembered = new Map(parsed.layers.map((layer) => [layer.id, layer.visible]));
          setLayers(
            buildPcbLayers(DEFAULT_COPPER_LAYERS).map((layer) => ({
              ...layer,
              visible: remembered.get(layer.id) ?? layer.visible,
            })),
          );
        }
        if (parsed.activeLayer) {
          setActiveLayer(parsed.activeLayer === 'solder_mask' || parsed.activeLayer === 'solder_mask_back'
            ? 'front_copper' : parsed.activeLayer);
        }
        if (parsed.activeTool) setActiveTool(parsed.activeTool);
        if (parsed.routeMode) setRouteMode(parsed.routeMode);
        if (parsed.gridSize) setGridSize(parsed.gridSize);
        if (typeof parsed.gridSnapEnabled === 'boolean') setGridSnapEnabled(parsed.gridSnapEnabled);
        if (typeof parsed.gridVisible === 'boolean') setGridVisible(parsed.gridVisible);
        if (typeof parsed.autoViaEnabled === 'boolean') setAutoViaEnabled(parsed.autoViaEnabled);
        if (typeof parsed.pourEntryMarkers === 'boolean') setPourEntryMarkers(parsed.pourEntryMarkers);
        if (typeof parsed.solidActivePours === 'boolean') setSolidActivePours(parsed.solidActivePours);
        if (parsed.selectionFilter) {
          setSelectionFilter({
            footprints: parsed.selectionFilter.footprints !== false,
            tracks: parsed.selectionFilter.tracks !== false,
            vias: parsed.selectionFilter.vias !== false,
            graphics: parsed.selectionFilter.graphics !== false,
          });
        }
      }
    } catch {
      localStorage.removeItem(storageKey);
    }
    setHydratedStorageKey(storageKey);
  }, [storageKey]);

  useEffect(() => {
    if (hydratedStorageKey !== storageKey) return;
    const preferences: StoredPreferences = {
      layerCount,
      layers,
      activeLayer,
      activeTool,
      routeMode,
      gridSize,
      gridSnapEnabled,
      gridVisible,
      autoViaEnabled,
      pourEntryMarkers,
      solidActivePours,
      selectionFilter,
    };
    localStorage.setItem(storageKey, JSON.stringify(preferences));
  }, [
    activeLayer,
    activeTool,
    autoViaEnabled,
    gridSize,
    gridSnapEnabled,
    gridVisible,
    hydratedStorageKey,
    layerCount,
    layers,
    pourEntryMarkers,
    routeMode,
    selectionFilter,
    solidActivePours,
    storageKey,
  ]);

  return {
    storageKey,
    hydrated: hydratedStorageKey === storageKey,
    layers,
    setLayers,
    layerCount,
    setLayerCount,
    activeLayer,
    setActiveLayer,
    activeTool,
    setActiveTool,
    routeMode,
    setRouteMode,
    traceWidth,
    setTraceWidth,
    viaDiameter,
    setViaDiameter,
    viaDrill,
    setViaDrill,
    gridSize,
    setGridSize,
    snapGridOverride,
    setSnapGridOverride,
    gridSnapEnabled,
    setGridSnapEnabled,
    gridVisible,
    setGridVisible,
    autoViaEnabled,
    setAutoViaEnabled,
    pourEntryMarkers,
    setPourEntryMarkers,
    solidActivePours,
    setSolidActivePours,
    selectionFilter,
    setSelectionFilter,
  };
}
