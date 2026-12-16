import { localized } from '../common/catalog';
import type { LocalizedMessage } from '../common/language';
/// Where every symbol and module block sits on the sheet, and keeping that in
/// step with the copy the server holds.
///
/// The placements belong to the project on the backend — the editor only draws
/// them, and the backend routes the wires from them. So the whole of this hook
/// is one problem: a set of coordinates edited locally at pointer speed and
/// owned remotely, with edits and echoes crossing on the wire.
///
/// Three things keep that from going wrong, and each of them exists because it
/// once did:
///
/// - **A pending signature.** A project fetched before our write landed still
///   carries the previous placements. Adopting it undoes the drag that caused
///   the write. So the signature of what was sent is held, and incoming layouts
///   are ignored until one matching it arrives.
/// - **A baseline, and a merge against it.** A remote change can arrive
///   mid-drag. Parts the operator is not touching take the server's new
///   position; the ones they are keep their live one. "Touching" is
///   local-differs-from-baseline, and the baseline is what the server last
///   confirmed.
/// - **A dirty flag.** Set the moment anything is placed locally, and read by
///   the hydration pass to choose merging over re-seeding. A part placed by the
///   operator but not yet known to the server has no baseline at all, so
///   without this the pass treats the sheet as unplaced and sends it to
///   auto-layout — taking the part straight back out of their hands.

import { useEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from 'react';
import { normalizeRotation } from './pinGeometry';
import type {
  ModuleInstancePlacementDto,
  SchematicModuleDto,
  SchematicPoint,
  SchematicProjectDto,
} from './types';

/// How long a placement change waits before being posted. Long enough that a
/// drag is one write rather than one per mouse move; the gesture's end cuts the
/// wait short (`flushLayoutWrite`), so it is never time the operator spends
/// waiting.
const LAYOUT_WRITE_DEBOUNCE_MS = 600;

/// Stable fingerprint of a set of symbol and module-instance placements, used
/// to tell our own write-back apart from a project fetched before it landed.
///
/// Must cover both maps: a signature scoped to components only treats an
/// incoming project as "our echo" the moment its components are unchanged, even
/// if the instance write it was meant to confirm hasn't landed yet — which
/// re-hydrates instancePositions from the stale pre-write layout and silently
/// reverts an in-flight module-instance drag.
function layoutSignature(
  components: Record<string, { x: number; y: number; rotation?: number }>,
  instances: Record<string, { x: number; y: number }> = {},
): string {
  const componentPart = Object.keys(components)
    .sort()
    .map((id) => {
      const p = components[id];
      return `${id}:${Math.round(p.x)},${Math.round(p.y)},${Math.round(p.rotation ?? 0)}`;
    })
    .join('|');
  const instancePart = Object.keys(instances)
    .sort()
    .map((id) => {
      const p = instances[id];
      return `${id}:${Math.round(p.x)},${Math.round(p.y)}`;
    })
    .join('|');
  return `${componentPart}::${instancePart}`;
}

type Params = {
  projectId: string;
  /// Identifies which sheet is open — the project, or a module within it.
  /// Changing it means a different drawing, and everything local is dropped.
  stateScopeKey: string;
  layoutEndpoint: string;
  canEditLayout: boolean;
  canEditCircuit: boolean;
  circuitModuleId: string | null;
  project: SchematicProjectDto | null;
  setProject: Dispatch<SetStateAction<SchematicProjectDto | null>>;
  /// The undo step in force. Layout writes echo it back so the server coalesces
  /// a whole drag into one step rather than one per debounce.
  historyToken: () => string;
  onStatus: (message: LocalizedMessage) => void;
  /// The placements changed, so the drawing the backend resolves from them has
  /// too and must be fetched again.
  onSheetChanged: () => void;
};

export function useSchematicLayout(params: Params) {
  const {
    projectId,
    stateScopeKey,
    layoutEndpoint,
    canEditLayout,
    canEditCircuit,
    circuitModuleId,
    project,
    setProject,
  } = params;

  const [componentPositions, setComponentPositions] = useState<Record<string, SchematicPoint>>({});
  const [componentRotations, setComponentRotations] = useState<Record<string, number>>({});
  const [instancePositions, setInstancePositions] = useState<Record<string, ModuleInstancePlacementDto>>({});
  const [hydratedScopeKey, setHydratedScopeKey] = useState<string | null>(null);

  // Set while the sheet has local placement edits that have not reached the
  // project yet, so an incoming project (e.g. from live-sync) does not snap
  // symbols back to their previous coordinates mid-drag.
  const dirtyRef = useRef(false);
  const hydratedProjectRef = useRef<string | null>(null);
  // Signature of the layout we last sent — see the note at the top.
  const pendingRef = useRef<string | null>(null);
  // Last positions the server acknowledged, keyed by component/instance id.
  const baselineRef = useRef<Record<string, { x: number; y: number; rotation?: number }>>({});
  const instanceBaselineRef = useRef<Record<string, ModuleInstancePlacementDto>>({});
  /// Posts the pending layout now instead of when the debounce expires. Held in
  /// a ref because the write closes over the positions of the render that
  /// scheduled it, and the release that flushes it comes from an event handler.
  const flushRef = useRef<(() => Promise<void>) | null>(null);
  // Undo must wait for a layout request already sent by the debounce. Without
  // this, its history request can reach the server first and find no edit yet.
  const inFlightWriteRef = useRef<Promise<void> | null>(null);

  // The hydration and write-back effects below read these through refs so they
  // can stay out of the dependency arrays — the write must not be rescheduled
  // because a callback identity changed.
  const paramsRef = useRef(params);
  paramsRef.current = params;

  /// Adopt a server layout while the user has local edits pending (e.g. a drag
  /// in progress): parts the user is not currently moving take the server's new
  /// position, in-flight parts keep their live position, and the server layout
  /// becomes the new baseline so the same parts are still recognised as
  /// in-flight on the next push. Local edits stay pending — the debounced
  /// write-back posts the merged result, and its echo clears the dirty flag.
  function mergeIncomingLayout(
    layout: {
      components?: Record<string, { x: number; y: number; rotation?: number }>;
      instances?: Record<string, ModuleInstancePlacementDto>;
    },
  ) {
    const serverPositions: Record<string, SchematicPoint> = {};
    const serverRotations: Record<string, number> = {};
    for (const [id, placement] of Object.entries(layout.components ?? {})) {
      serverPositions[id] = { x: placement.x, y: placement.y };
      if (placement.rotation) {
        serverRotations[id] = placement.rotation;
      }
    }
    const serverInstances = { ...(layout.instances ?? {}) };

    // Components the user is actively moving (local position != last baseline).
    const inFlightIds = new Set<string>();
    for (const [id, point] of Object.entries(componentPositions)) {
      if (id.includes('#')) {
        continue;
      }
      const base = baselineRef.current[id];
      if (base && (base.x !== point.x || base.y !== point.y)) {
        inFlightIds.add(id);
      }
    }
    const instanceInFlightIds = new Set<string>();
    for (const [id, inst] of Object.entries(instancePositions)) {
      const base = instanceBaselineRef.current[id];
      if (base && (base.x !== inst.x || base.y !== inst.y)) {
        instanceInFlightIds.add(id);
      }
    }

    const positions: Record<string, SchematicPoint> = {};
    const rotations: Record<string, number> = {};
    for (const [id, point] of Object.entries(serverPositions)) {
      if (inFlightIds.has(id)) {
        positions[id] = componentPositions[id];
        if (componentRotations[id] !== undefined) {
          rotations[id] = componentRotations[id];
        }
      } else {
        positions[id] = point;
        if (serverRotations[id] !== undefined) {
          rotations[id] = serverRotations[id];
        }
      }
    }
    // Local placements the server layout does not know yet stay put.
    for (const [id, point] of Object.entries(componentPositions)) {
      if (id.includes('#') || id in positions) {
        continue;
      }
      positions[id] = point;
      if (componentRotations[id] !== undefined) {
        rotations[id] = componentRotations[id];
      }
    }
    const instances: Record<string, ModuleInstancePlacementDto> = {};
    for (const [id, inst] of Object.entries(serverInstances)) {
      instances[id] = instanceInFlightIds.has(id) && instancePositions[id] ? instancePositions[id] : inst;
    }
    for (const [id, inst] of Object.entries(instancePositions)) {
      if (!(id in instances)) {
        instances[id] = inst;
      }
    }

    setComponentPositions(positions);
    setComponentRotations(rotations);
    setInstancePositions(instances);
    // The baseline tracks what the server knows, so a part the user keeps
    // dragging is still seen as in-flight on the next push.
    baselineRef.current = { ...serverPositions };
    instanceBaselineRef.current = { ...serverInstances };
  }

  /// Fold a confirmed layout write back into `project`, which the write's own
  /// response never updates (it only bumps the sheet revision). Without this,
  /// `project.schematic.layout` still reflects the placements from before the
  /// write, and merely holding that stale snapshot is harmless — until the
  /// operator switches sheet (e.g. double-clicking a module instance to open
  /// it, then returning). That switch re-hydrates from `project`
  /// unconditionally, so the just-confirmed write is discarded, and the
  /// write-back effect then re-posts that stale (missing) state, erasing what
  /// the server had.
  function applyConfirmedLayout(
    prev: SchematicProjectDto | null,
    components: Record<string, { x: number; y: number; rotation: number }>,
    instances: Record<string, ModuleInstancePlacementDto>,
  ): SchematicProjectDto | null {
    if (!prev) {
      return prev;
    }
    if (circuitModuleId) {
      // `SchematicProjectDto` only declares the flat top-level projection; the
      // root project the server actually returns carries every module.
      const root = prev as SchematicProjectDto & {
        schematic: { modules?: Record<string, SchematicModuleDto> };
      };
      const module = root.schematic.modules?.[circuitModuleId];
      if (!module) {
        return prev;
      }
      return {
        ...root,
        schematic: {
          ...root.schematic,
          modules: {
            ...root.schematic.modules,
            [circuitModuleId]: {
              ...module,
              layout: { ...module.layout, components, instances },
            },
          },
        },
      } as SchematicProjectDto;
    }
    return {
      ...prev,
      schematic: {
        ...prev.schematic,
        layout: { ...prev.schematic.layout, components, instances },
      },
    };
  }

  // The sheet layout belongs to the project on the backend: the editor only
  // draws it. Positions arrive with the project, so hydrate whenever it does —
  // waiting on projectId alone ran before the project had loaded and left the
  // stored layout unused.
  useEffect(() => {
    const layout = project?.schematic?.layout;
    if (!project) {
      return;
    }
    const switchedProject = hydratedProjectRef.current !== stateScopeKey;
    const incoming = layoutSignature(layout?.components ?? {}, layout?.instances ?? {});
    if (!switchedProject) {
      if (pendingRef.current !== null) {
        if (incoming !== pendingRef.current) {
          // A remote change arrived while our own write was in flight. Adopt it,
          // but keep the parts the user is currently moving at their live spot.
          if (layout) {
            mergeIncomingLayout(layout);
          }
          return;
        }
        pendingRef.current = null;
        dirtyRef.current = false;
      } else if (dirtyRef.current) {
        // A remote change arrived while the user has local edits pending: merge
        // it in rather than dropping it, so MCP/API moves show up live even in
        // the middle of a drag.
        if (layout) {
          mergeIncomingLayout(layout);
        }
        return;
      }
    } else {
      pendingRef.current = null;
      dirtyRef.current = false;
    }
    hydratedProjectRef.current = stateScopeKey;
    const positions: Record<string, SchematicPoint> = {};
    const rotations: Record<string, number> = {};
    const instances = { ...(layout?.instances ?? {}) };
    for (const [id, placement] of Object.entries(layout?.components ?? {})) {
      positions[id] = { x: placement.x, y: placement.y };
      if (placement.rotation) {
        rotations[id] = placement.rotation;
      }
    }
    // The server's layout is now the editor's baseline for in-flight detection.
    baselineRef.current = { ...positions };
    instanceBaselineRef.current = { ...instances };
    setComponentPositions(positions);
    setComponentRotations(rotations);
    setInstancePositions(instances);
    setHydratedScopeKey(stateScopeKey);

    // Anything the project has not placed yet is laid out by the backend, so
    // the coordinates come from one place and stay put between sessions.
    const unplaced = (project.schematic.components ?? []).some((c) => !(c.id in positions));
    if (unplaced && canEditCircuit && !circuitModuleId) {
      void fetch(`/api/v1/projects/${projectId}/schematic/auto-layout`, { method: 'POST', headers: { 'x-air-eda-source': 'automatic' } })
        .then((r) => (r.ok ? r.json() : null))
        .then((updated: SchematicProjectDto | null) => {
          if (updated) {
            setProject(updated);
          }
        })
        .catch(() => {
          paramsRef.current.onStatus(localized('schematic.offlinePlace'));
        });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project, projectId, canEditCircuit, circuitModuleId, stateScopeKey]);

  // Write-back of the sheet layout, debounced so a drag in progress does not
  // post once per mouse move. `flushLayoutWrite` cuts the wait short when the
  // gesture ends.
  useEffect(() => {
    // Hydration changes local state too, but it is not an edit. Scheduling a
    // write for it creates a no-op history entry, so Undo only appears to undo
    // itself. Only a layout mutator marks this mirror dirty.
    if (hydratedScopeKey !== stateScopeKey || !canEditLayout || !dirtyRef.current) {
      return;
    }
    let timer: number | null = null;

    const write = (): Promise<void> => {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
      flushRef.current = null;
      // Keyed by component id, matching what the backend stores.
      const components: Record<string, { x: number; y: number; rotation: number }> = {};
      for (const [id, point] of Object.entries(componentPositions)) {
        if (id.includes('#')) {
          continue;
        }
        components[id] = { x: point.x, y: point.y, rotation: componentRotations[id] ?? 0 };
      }
      // Recorded before the request goes out: while it is in flight the project
      // still reports the previous placements, and that echo must not win.
      pendingRef.current = layoutSignature(components, instancePositions);
      const token = paramsRef.current.historyToken();
      const request = fetch(layoutEndpoint, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ components, instances: instancePositions, history_token: token }),
      })
        .then((response) => {
          if (!response.ok) {
            throw new Error(`layout write failed: ${response.status}`);
          }
          // Positions changed, so the routes the backend draws changed too.
          paramsRef.current.onSheetChanged();
          setProject((previous) => applyConfirmedLayout(previous, components, instancePositions));
        })
        .catch(() => {
          pendingRef.current = null;
          paramsRef.current.onStatus(localized('schematic.offlineSave'));
        });
      inFlightWriteRef.current = request;
      void request.then(
        () => {
          if (inFlightWriteRef.current === request) inFlightWriteRef.current = null;
        },
        () => {
          if (inFlightWriteRef.current === request) inFlightWriteRef.current = null;
        },
      );
      return request;
    };

    flushRef.current = write;
    timer = window.setTimeout(write, LAYOUT_WRITE_DEBOUNCE_MS);
    return () => {
      if (timer !== null) {
        clearTimeout(timer);
      }
      if (flushRef.current === write) {
        flushRef.current = null;
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hydratedScopeKey, layoutEndpoint, componentPositions, componentRotations, instancePositions, canEditLayout, stateScopeKey]);

  /// The canvas addresses symbols by instance key ("<id>#<index>"); the project
  /// stores placements by component id. Everything that writes the layout goes
  /// through here so the two never drift apart again.
  function layoutKey(key: string): string {
    const hash = key.indexOf('#');
    return hash < 0 ? key : key.slice(0, hash);
  }

  // The canvas addresses symbols by instance key; publish each placement under
  // both that and the component id so lookups and drags resolve either way.
  const componentPositionsForCanvas = useMemo(() => {
    const out: Record<string, SchematicPoint> = { ...componentPositions };
    (project?.schematic.components ?? []).forEach((component, index) => {
      const point = componentPositions[component.id];
      if (point) {
        out[`${component.id}#${index}`] = point;
      }
    });
    return out;
  }, [componentPositions, project]);

  const componentRotationsForCanvas = useMemo(() => {
    const out: Record<string, number> = { ...componentRotations };
    (project?.schematic.components ?? []).forEach((component, index) => {
      const rotation = componentRotations[component.id];
      if (rotation !== undefined) {
        out[`${component.id}#${index}`] = rotation;
      }
    });
    return out;
  }, [componentRotations, project]);

  function moveComponentTo(rawId: string, x: number, y: number) {
    const componentId = layoutKey(rawId);
    dirtyRef.current = true;
    setComponentPositions((previous) => {
      const current = previous[componentId];
      if (!current) {
        return previous;
      }

      return {
        ...previous,
        [componentId]: { x, y },
      };
    });
  }

  function moveModuleInstanceTo(
    instanceId: string,
    x: number,
    y: number,
    size?: { width: number; height: number },
  ) {
    dirtyRef.current = true;
    setInstancePositions((previous) => {
      const current = previous[instanceId] ?? size ?? { width: 180, height: 80 };
      return { ...previous, [instanceId]: { ...current, x, y } };
    });
  }

  function nudgeComponent(rawId: string, dx: number, dy: number) {
    if (rawId.startsWith('module-instance:')) {
      const instanceId = rawId.slice('module-instance:'.length);
      dirtyRef.current = true;
      setInstancePositions((previous) => {
        const current = previous[instanceId];
        if (!current) {
          return previous;
        }
        return { ...previous, [instanceId]: { ...current, x: current.x + dx, y: current.y + dy } };
      });
      return;
    }
    const componentId = layoutKey(rawId);
    dirtyRef.current = true;
    setComponentPositions((previous) => {
      const current = previous[componentId];
      if (!current) {
        return previous;
      }

      // The sheet is endless: symbols are not clamped to a canvas rectangle.
      return { ...previous, [componentId]: { x: current.x + dx, y: current.y + dy } };
    });
  }

  function rotateComponent(rawId: string, step: number) {
    const componentId = layoutKey(rawId);
    dirtyRef.current = true;
    setComponentRotations((previous) => ({
      ...previous,
      [componentId]: normalizeRotation((previous[componentId] ?? 0) + step),
    }));
  }

  /// Record where something was dropped, before the changeset that creates it
  /// has been answered.
  ///
  /// Deliberately before: the response re-runs the hydration pass, and a
  /// project whose layout has no placement for a component sends the whole
  /// sheet off to auto-layout — which would take the part straight back out of
  /// the operator's hands. A local placement plus the dirty flag makes that
  /// pass merge instead, and `flushLayoutWrite` then sends it on.
  function seedComponentPlacement(componentId: string, at: SchematicPoint) {
    dirtyRef.current = true;
    setComponentPositions((previous) => ({ ...previous, [componentId]: { x: at.x, y: at.y } }));
  }

  function seedInstancePlacement(instanceId: string, placement: ModuleInstancePlacementDto) {
    dirtyRef.current = true;
    setInstancePositions((previous) => ({ ...previous, [instanceId]: placement }));
  }

  /// The gesture is over, so there is nothing left to coalesce: post the layout
  /// now rather than making the operator wait out a debounce that exists only to
  /// throttle a drag that has already ended. The backend routes the wires from
  /// the placements, so this is what the redrawn sheet is waiting on.
  async function flushLayoutWrite() {
    if (dirtyRef.current) {
      const scheduledWrite = flushRef.current;
      if (scheduledWrite) {
        await scheduledWrite();
      }
    }
    await inFlightWriteRef.current;
  }

  /// Forget that a write is outstanding. Undo and redo replace the whole
  /// project from the server, so whatever was in flight no longer describes
  /// anything — waiting for its echo would only reject the restored layout.
  function forgetPendingWrite() {
    pendingRef.current = null;
    dirtyRef.current = false;
  }

  return {
    componentPositions,
    componentRotations,
    instancePositions,
    setInstancePositions,
    componentPositionsForCanvas,
    componentRotationsForCanvas,
    layoutKey,
    moveComponentTo,
    moveModuleInstanceTo,
    nudgeComponent,
    rotateComponent,
    seedComponentPlacement,
    seedInstancePlacement,
    flushLayoutWrite,
    forgetPendingWrite,
  };
}
