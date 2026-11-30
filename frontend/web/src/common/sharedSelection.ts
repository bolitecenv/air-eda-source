import { useEffect, useMemo, useRef } from 'react';
import { physicalComponentId } from '../schematic/symbolUnits';
import { LatestRequestQueue } from './latestRequestQueue';

/// What the editor has selected, as the MCP `get_selection` tool reads it.
/// PCB kinds: part, trace, via, drawing. Schematic: component, module_instance.
export type SharedSelectionItem = { kind: string; id: string };

export type SharedSelection = {
  view: 'pcb' | 'schematic';
  /// The schematic sheet shown; schematic ids are local to it.
  moduleId?: string | null;
  items: SharedSelectionItem[];
  /// PCB: the board side being looked at, so "this part" is read on that side.
  activeSide?: 'front' | 'back' | null;
};

/// One id per editor tab, so an agent can tell which tab spoke last.
const CLIENT_ID = typeof crypto !== 'undefined' && 'randomUUID' in crypto
  ? crypto.randomUUID()
  : `tab-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;

/// Schematic selection keys are instance keys: `<component id>#<n>` for a
/// part, `module-instance:<id>` for a module box. The server wants the ids.
export function schematicSelectionItems(keys: readonly string[]): SharedSelectionItem[] {
  return dedupe(keys.map((key) => key.startsWith('module-instance:')
    ? { kind: 'module_instance', id: key.slice('module-instance:'.length) }
    : { kind: 'component', id: physicalComponentId(key) }));
}

/// The PCB keeps a single click in `selected` and a multi-selection in
/// `selectedItems` / `selectedPartIds`; together they are what is highlighted.
export function pcbSelectionItems(
  selected: SharedSelectionItem | null,
  selectedItems: readonly SharedSelectionItem[],
  selectedPartIds: readonly string[],
): SharedSelectionItem[] {
  return dedupe([
    ...(selected ? [selected] : []),
    ...selectedItems,
    ...selectedPartIds.map((id) => ({ kind: 'part', id })),
  ]);
}

function dedupe(items: SharedSelectionItem[]): SharedSelectionItem[] {
  const seen = new Set<string>();
  return items.filter((item) => {
    const key = `${item.kind}:${item.id}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function selectionSignature(selection: SharedSelection | null): string {
  if (!selection) return '';
  const items = selection.items.map((item) => `${item.kind}:${item.id}`).sort().join('|');
  return `${selection.view}@${selection.moduleId ?? ''}/${selection.activeSide ?? ''}#${items}`;
}

/// Reports the selection to the server as it changes. At most one request is
/// in flight; a burst of changes collapses into the newest. A tab that has not
/// selected anything yet sends nothing, so opening a second tab does not wipe
/// the selection the first one is sharing. Leaving the editors (`null`)
/// reports an empty selection: the canvas that held it is gone.
export function useSharedSelection(projectId: string, selection: SharedSelection | null, enabled = true) {
  const queue = useMemo(() => new LatestRequestQueue<{ projectId: string; selection: SharedSelection }>(
    async ({ projectId: id, selection: next }) => {
      await fetch(`/api/v1/projects/${encodeURIComponent(id)}/selection`, {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          client_id: CLIENT_ID,
          view: next.view,
          module_id: next.moduleId ?? null,
          items: next.items,
          active_side: next.activeSide ?? null,
        }),
      });
    },
  ), []);
  const lastSent = useRef<{ projectId: string; signature: string; view: SharedSelection['view'] } | null>(null);
  const signature = selectionSignature(selection);

  useEffect(() => {
    if (!enabled) return;
    const last = lastSent.current?.projectId === projectId ? lastSent.current : null;
    let next = selection;
    if (!next) {
      if (!last || last.signature === selectionSignature({ view: last.view, items: [] })) return;
      next = { view: last.view, items: [] };
    } else if (!last && next.items.length === 0) {
      return;
    }
    const nextSignature = selectionSignature(next);
    if (last?.signature === nextSignature) return;
    lastSent.current = { projectId, signature: nextSignature, view: next.view };
    queue.submit({ projectId, selection: next });
    // `signature` stands for `selection`'s content.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projectId, signature, queue, enabled]);
}
