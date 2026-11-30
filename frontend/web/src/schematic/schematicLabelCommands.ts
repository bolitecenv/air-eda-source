import { netLabelName, nextNetLabelKey, type HierarchyCanvasModel } from './hierarchyCanvas';
import { movableLabelHitBox } from './schematicHelpers';
import type { SchematicPoint } from './types';
import type { useSheetSelection } from './useSheetSelection';
import type { useSheetLabelPlacements } from './useSheetLabelPlacements';
import type { SchematicSelectionFilter, SchematicWorkspaceProps } from './workspaceTypes';

type Labels = ReturnType<typeof useSheetLabelPlacements>;
type Params = {
  props: Pick<SchematicWorkspaceProps, 'selectedComponentIds' | 'canEditLayout' | 'canEditCircuit'
    | 'layoutEndpoint' | 'onLayoutPersisted' | 'onLabelPin' | 'onBeginLayoutChange'>;
  hierarchyCanvas: Pick<HierarchyCanvasModel, 'netLabels' | 'labels' | 'terminals'>;
  sheetSelection: Pick<ReturnType<typeof useSheetSelection>, 'clear' | 'select' | 'selectedLabelKey'>;
  selectionFilter: Pick<SchematicSelectionFilter, 'labels'>;
  labelPositionsRef: Labels['labelPositionsRef'];
  dropLabelPlacement: Labels['dropped'];
  clearLabelPlacement: Labels['clearLabelPlacement'];
  placeLabelPlacement: Labels['place'];
  labelMirrors: Set<string>;
  setLabelMirrors: (mirrors: Set<string>) => void;
};

/** Label edits own placement keys, mirror state and batch persistence together. */
export function createSchematicLabelCommands({
  props, hierarchyCanvas, sheetSelection, selectionFilter, labelPositionsRef, dropLabelPlacement,
  clearLabelPlacement, placeLabelPlacement, labelMirrors, setLabelMirrors,
}: Params) {
  function unDrawWire(key: string) {
    void clearLabelPlacement(`net-label:${key}`);
  }

  /// Drop the stored positions of net names whose wire is gone. A name is keyed
  /// either by the wire (`net-label:<wire>`) or, where a net is drawn as stubs,
  /// by the wire and the pin it stands at (`net-label:<wire>:<pin>`).
  function dropStaleWireNamePlacements(liveWireKeys: Set<string>) {
    const stale = Object.keys(labelPositionsRef.current).filter((key) => {
      const rest = key.startsWith('net-label:') ? key.slice('net-label:'.length) : null;
      if (rest === null || liveWireKeys.has(rest)) {
        return false;
      }
      const cut = rest.lastIndexOf(':');
      return cut < 0 || !liveWireKeys.has(rest.slice(0, cut));
    });
    for (const key of stale) {
      void clearLabelPlacement(key);
    }
  }

  /// Take a free-standing label off the sheet. It lives only in the layout, so
  /// removing the placement removes the label — the net it named is left alone,
  /// because other things may still be on it and a net is not the label's to
  /// delete.
  async function removeNetLabel(key: string) {
    if (netLabelName(key) === null) {
      return;
    }
    const labels = dropLabelPlacement(key);
    sheetSelection.clear();
    // Its index is free for the next label of that name, which must not come
    // back mirrored.
    const mirrors = labelMirrors.has(key) ? withoutMirror(key) : null;
    if (props.layoutEndpoint) {
      await fetch(props.layoutEndpoint, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(mirrors ? { labels, label_mirrors: mirrors } : { labels }),
      }).catch(() => {
        /* surfaced by the controller's own layout write-back */
      });
    }
    props.onLayoutPersisted();
  }

  /// Every label a marquee touches: free-standing net labels, the names at
  /// pins, and a module sheet's hierarchical labels.
  function labelsInBox(box: { x1: number; y1: number; x2: number; y2: number }): string[] {
    if (!selectionFilter.labels) return [];
    const touches = (hit: { x: number; y: number; width: number; height: number }) =>
      hit.x <= box.x2 && hit.x + hit.width >= box.x1 && hit.y <= box.y2 && hit.y + hit.height >= box.y1;
    const keys: string[] = [];
    for (const label of hierarchyCanvas.netLabels) {
      const hit = labelMirrors.has(label.key)
        ? movableLabelHitBox(label.x - 10, label.y - 4, label.net, 'end')
        : movableLabelHitBox(label.x + 10, label.y - 4, label.net, 'start');
      if (touches(hit) || touches({ x: label.x - 3, y: label.y - 3, width: 6, height: 6 })) keys.push(label.key);
    }
    for (const label of hierarchyCanvas.labels) {
      if (touches(movableLabelHitBox(label.x, label.y, label.name, label.anchor))) keys.push(label.key);
    }
    for (const port of hierarchyCanvas.terminals) {
      if (touches({ x: port.x - 4, y: port.y - 4, width: 8, height: 8 })) keys.push(port.key);
    }
    return keys;
  }

  /// Delete a marquee's labels in one go: the free-standing ones in a single
  /// layout write (one at a time, each write would race the last and drop
  /// another's removal), and each pin's name by taking the pin off its net —
  /// except on a part that is being deleted with them, whose pins go anyway.
  function deleteLabelSet(keys: string[]): boolean {
    const free = keys.filter((key) => netLabelName(key) !== null);
    const deletingComponents = new Set(props.selectedComponentIds.map((key) => key.replace(/#\d+$/, '')));
    const pins = keys
      .map((key) => hierarchyCanvas.labels.find((candidate) => candidate.key === key))
      .filter((label): label is NonNullable<typeof label> => Boolean(label))
      .filter((label) => !deletingComponents.has(label.pin.split(':')[0]));
    let acted = false;
    if (free.length > 0 && props.canEditLayout) {
      let labels: Record<string, SchematicPoint> = labelPositionsRef.current;
      for (const key of free) labels = dropLabelPlacement(key);
      const nextMirrors = new Set(labelMirrors);
      free.forEach((key) => nextMirrors.delete(key));
      const mirrorsChanged = nextMirrors.size !== labelMirrors.size;
      if (mirrorsChanged) setLabelMirrors(nextMirrors);
      if (props.layoutEndpoint) {
        void fetch(props.layoutEndpoint, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(mirrorsChanged ? { labels, label_mirrors: [...nextMirrors] } : { labels }),
        })
          .then(() => props.onLayoutPersisted())
          .catch(() => {
            /* surfaced by the controller's own layout write-back */
          });
      }
      acted = true;
    }
    if (pins.length > 0 && props.canEditCircuit) {
      void (async () => {
        for (const label of pins) {
          await props.onLabelPin(label.pin, '');
          void clearLabelPlacement(label.key);
        }
      })();
      acted = true;
    }
    return acted;
  }

  function withoutMirror(key: string): string[] {
    const next = new Set(labelMirrors);
    next.delete(key);
    setLabelMirrors(next);
    return [...next];
  }

  function postLabelMirrors(mirrors: string[]): Promise<void> {
    if (!props.layoutEndpoint) return Promise.resolve();
    return fetch(props.layoutEndpoint, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ label_mirrors: mirrors }),
    })
      .then(() => props.onLayoutPersisted())
      .catch(() => {
        /* surfaced by the controller's own layout write-back */
      });
  }

  /// The selected free-standing label, if that is what is selected.
  const selectedFreeLabelKey = sheetSelection.selectedLabelKey && netLabelName(sheetSelection.selectedLabelKey) !== null
    ? sheetSelection.selectedLabelKey
    : null;

  /// Swap which side of its anchor a label's text sits on. The anchor is the
  /// electrical point, so nothing it is wired to moves.
  function toggleSelectedLabelMirror() {
    const key = selectedFreeLabelKey;
    if (!key || !props.canEditLayout) return;
    const next = new Set(labelMirrors);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    props.onBeginLayoutChange();
    setLabelMirrors(next);
    void postLabelMirrors([...next]);
  }

  /// A free-standing label is its name: its key in `layout.labels` carries it,
  /// so renaming files the same spot under a key for the new name. A pin's
  /// label is that pin's net, so renaming it moves the pin instead.
  async function renameLabel(key: string, name: string) {
    if (netLabelName(key) !== null) {
      const at = labelPositionsRef.current[key]
        ?? hierarchyCanvas.netLabels.find((label) => label.key === key);
      if (!at || !props.canEditLayout) {
        return;
      }
      props.onBeginLayoutChange();
      const remaining = dropLabelPlacement(key);
      const renamed = nextNetLabelKey(remaining, name);
      await placeLabelPlacement(renamed, { x: at.x, y: at.y });
      if (labelMirrors.has(key)) {
        const mirrors = withoutMirror(key);
        mirrors.push(renamed);
        setLabelMirrors(new Set(mirrors));
        await postLabelMirrors(mirrors);
      }
      sheetSelection.select(renamed);
      props.onLayoutPersisted();
      return;
    }
    const pin = hierarchyCanvas.labels.find((candidate) => candidate.key === key)?.pin;
    if (pin && props.canEditCircuit) {
      await props.onLabelPin(pin, name);
      props.onLayoutPersisted();
    }
  }

  return {
    unDrawWire, dropStaleWireNamePlacements, removeNetLabel, labelsInBox, deleteLabelSet,
    selectedFreeLabelKey, toggleSelectedLabelMirror, renameLabel,
  };
}
