import { useEffect, useRef, useState } from 'react';
import type { SchematicAnnotationDto, SchematicPageDto } from './types';
import type { useSheetAnnotations } from './useSheetAnnotations';
import type { useSheetLabelPlacements } from './useSheetLabelPlacements';
import type { LayoutHistorySnapshot, SchematicWorkspaceProps } from './workspaceTypes';

type Labels = ReturnType<typeof useSheetLabelPlacements>;
type Annotations = ReturnType<typeof useSheetAnnotations>;
type Params = {
  props: Pick<SchematicWorkspaceProps,
    'project' | 'activeModuleId' | 'canEditLayout' | 'layoutEndpoint'
    | 'onLayoutPersisted' | 'onRegisterLayoutHistoryAdapter' | 'onBeginLayoutChange'>;
  labelPositions: Labels['labelPositions'];
  labelPositionsRef: Labels['labelPositionsRef'];
  hydrateLabelPlacements: Labels['hydrate'];
  adoptLabelPlacements: Labels['adopt'];
  hydrateAnnotations: Annotations['hydrate'];
  adoptAnnotations: Annotations['adopt'];
  captureAnnotations: () => Record<string, SchematicAnnotationDto>;
  clearSelection: () => void;
};

/** Hydrates sheet overlays and owns their debounced persistence and history adapter.
 * Component positions remain the controller's responsibility. */
export function useSchematicOverlayPersistence({
  props, labelPositions, labelPositionsRef, hydrateLabelPlacements, adoptLabelPlacements,
  hydrateAnnotations, adoptAnnotations, captureAnnotations, clearSelection,
}: Params) {
  const [layoutOverlaysHydrated, setLayoutOverlaysHydrated] = useState(false);
  const layoutScopeRef = useRef<string | null>(null);
  const [page, setPage] = useState<SchematicPageDto | null>(null);
  const pageRef = useRef(page);
  const layoutOverlayPersistenceTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [labelMirrors, setLabelMirrors] = useState<Set<string>>(() => new Set());

  // Label placements, annotations, and page size are part of the project's
  // layout, so the sheet looks the same wherever it is opened.
  const projectId = props.project?.id ?? null;
  useEffect(() => {
    if (layoutOverlayPersistenceTimerRef.current !== null) {
      clearTimeout(layoutOverlayPersistenceTimerRef.current);
      layoutOverlayPersistenceTimerRef.current = null;
    }
    const scopeKey = `${projectId ?? ''}:${props.activeModuleId ?? ''}`;
    const switchedScope = layoutScopeRef.current !== scopeKey;
    layoutScopeRef.current = scopeKey;

    setLayoutOverlaysHydrated(false);
    const incomingLabels = props.project?.schematic?.layout?.labels ?? {};
    const incomingAnnotations = props.project?.schematic?.layout?.annotations ?? {};

    hydrateLabelPlacements(incomingLabels, switchedScope);
    hydrateAnnotations(incomingAnnotations, switchedScope);
    setLabelMirrors(new Set(props.project?.schematic?.layout?.label_mirrors ?? []));

    pageRef.current = props.project?.schematic?.layout?.page ?? null;
    if (switchedScope) {
      clearSelection();
    }
    setPage(pageRef.current);
    setLayoutOverlaysHydrated(true);
    // Re-seed when the project id, module, or project data changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId, props.activeModuleId, props.project]);

  // These mirrors run during render, not in an effect, and that ordering
  // is the whole point. Effects run in declaration order, so a mirror written
  // as `useEffect(() => { ref.current = state })` fires *after* the hydration
  // effect above and writes the render's own (still stale) state back over
  // what hydration just put there. The next hydration pass then reads an empty
  // ref, concludes the operator deleted every placement, and drops them from
  // the merge — which is how a set of saved label and port placements silently
  // became `{}` and got posted back over the ones on the server.
  //
  // Assigned here they are simply "the latest committed value", which is what
  // the handlers and the merge both need them to be.
  pageRef.current = page;

  useEffect(() => {
    const layoutEndpoint = props.layoutEndpoint;
    if (!layoutOverlaysHydrated || !projectId || !props.canEditLayout || !layoutEndpoint) {
      return;
    }
    layoutOverlayPersistenceTimerRef.current = setTimeout(() => {
      // Label placements only — the component placements are owned by the
      // controller's write-back, and sending a stale copy here used to undo
      // symbol drags.
      void fetch(layoutEndpoint, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ labels: labelPositions }),
      })
        .then(() => {
          // The backend routes label stubs from these placements, so its drawing
          // has changed and the sheet has to be fetched again. Nothing else asks
          // for it: this write does not go through the controller.
          props.onLayoutPersisted();
        })
        .catch(() => {
          /* surfaced by the controller's own layout write-back */
        });
    }, 600);
    return () => {
      if (layoutOverlayPersistenceTimerRef.current !== null) {
        clearTimeout(layoutOverlayPersistenceTimerRef.current);
        layoutOverlayPersistenceTimerRef.current = null;
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId, labelPositions, layoutOverlaysHydrated, props.canEditLayout, props.layoutEndpoint, props.activeModuleId]);

  useEffect(() => {
    if (!layoutOverlaysHydrated || !projectId || !props.canEditLayout || !props.layoutEndpoint) {
      return;
    }

    const layoutEndpoint = props.layoutEndpoint;
    return props.onRegisterLayoutHistoryAdapter({
      capture: () => structuredClone({ labels: labelPositionsRef.current, page: pageRef.current, annotations: captureAnnotations() } satisfies LayoutHistorySnapshot),
      apply: (restored, options) => {
        const labels = structuredClone(restored.labels ?? {});
        const restoredPage = restored.page ?? null;
        const restoredAnnotations = structuredClone(restored.annotations ?? {});
        if (layoutOverlayPersistenceTimerRef.current !== null) {
          clearTimeout(layoutOverlayPersistenceTimerRef.current);
          layoutOverlayPersistenceTimerRef.current = null;
        }
        pageRef.current = restoredPage;
        adoptLabelPlacements(labels);
        setPage(restoredPage);
        adoptAnnotations(restoredAnnotations);
        // After a server undo the backend already holds the restored layout, so
        // posting it again would record a fresh undo step and break redo.
        if (options?.persist === false) {
          return;
        }
        void fetch(layoutEndpoint, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ labels, page: restoredPage, annotations: restoredAnnotations }),
        }).catch(() => {
          /* the restored sheet remains local; later layout writes retry */
        });
      },
    });
  }, [projectId, layoutOverlaysHydrated, props.activeModuleId, props.canEditLayout, props.layoutEndpoint, props.onRegisterLayoutHistoryAdapter]);


  function applyPage(next: SchematicPageDto | null) {
    if (!props.canEditLayout) return;
    props.onBeginLayoutChange();
    pageRef.current = next;
    setPage(next);
    if (!projectId) {
      return;
    }
    if (!props.layoutEndpoint) return;
    void fetch(props.layoutEndpoint, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ page: next }),
    }).catch(() => {
      /* the sheet still draws locally; the next save will retry */
    });
  }

  async function flushLabels() {
    if (layoutOverlayPersistenceTimerRef.current !== null && props.layoutEndpoint) {
      clearTimeout(layoutOverlayPersistenceTimerRef.current); layoutOverlayPersistenceTimerRef.current = null;
      const response = await fetch(props.layoutEndpoint, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ labels: labelPositionsRef.current }) });
      if (!response.ok) throw new Error(await response.text());
    }
  }

  return { page, applyPage, labelMirrors, setLabelMirrors, flushLabels };
}
