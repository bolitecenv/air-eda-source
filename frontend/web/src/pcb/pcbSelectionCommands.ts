import type { PcbControllerParams, PcbProjectInput, PcbSelected } from './types';
import type { usePcbBoardState } from './usePcbBoardState';
import type { usePcbSelectionInteraction } from './usePcbSelectionInteraction';
import type { usePcbZoneTool } from './usePcbZoneTool';
import type { usePcbTextTool } from './usePcbTextTool';
import { rotateText } from './rendering/pcbText';

type Params = Pick<PcbControllerParams, 'projectId' | 'setProject'>
  & Pick<ReturnType<typeof usePcbBoardState>, 'parts' | 'setParts' | 'setTraces' | 'setDrawings' | 'setTexts' | 'setVias' | 'flushPendingWrite' | 'applyServerBoard'>
  & Pick<ReturnType<typeof usePcbSelectionInteraction>, 'selected' | 'selectedPartIds' | 'selectedItems' | 'clearSelection'>
  & {
    zoneTool: Pick<ReturnType<typeof usePcbZoneTool>, 'editingZoneId' | 'remove'>;
    textTool: Pick<ReturnType<typeof usePcbTextTool>, 'setSettings'>;
    pushHistory: () => void;
    setStatus: (status: string) => void;
    uiText?: (ja: string, en: string) => string;
  };

/** Selection edits share lock filtering, history boundaries, and board adoption. */
export function createPcbSelectionCommands({
  projectId, setProject, parts, selected, selectedPartIds, selectedItems, setParts, setTraces,
  setDrawings, setTexts, setVias, clearSelection, zoneTool, textTool, pushHistory, flushPendingWrite,
  applyServerBoard, setStatus, uiText = (_ja: string, en: string) => en,
}: Params) {
  function deleteSelectedItem() {
    // Delete the whole multi-selection (marquee) when present, otherwise fall
    // back to the single selected item / part group.
    const targets: Array<Exclude<PcbSelected, null>> = selectedItems.length > 0
      ? selectedItems
      : selectedPartIds.length > 0
        ? selectedPartIds.map((id) => ({ kind: 'part' as const, id }))
        : selected
          ? [selected]
          : [];

    if (targets.length === 0) {
      if (zoneTool.editingZoneId) {
        void zoneTool.remove(zoneTool.editingZoneId);
        return;
      }
      setStatus(uiText('削除する対象を選択してください', 'Select an item to delete.'));
      return;
    }

    const lockedIds = new Set(parts.filter((part) => part.locked).map((part) => part.id));
    const partIds = new Set(
      targets.filter((item) => item.kind === 'part' && !lockedIds.has(item.id)).map((item) => item.id),
    );
    const traceIds = new Set(targets.filter((item) => item.kind === 'trace').map((item) => item.id));
    const drawingIds = new Set(targets.filter((item) => item.kind === 'drawing').map((item) => item.id));
    const textIds = new Set(targets.filter((item) => item.kind === 'text').map((item) => item.id));
    const viaIds = new Set(targets.filter((item) => item.kind === 'via').map((item) => item.id));

    pushHistory();
    if (textIds.size > 0) setTexts((all) => all.filter((t) => !textIds.has(t.id)));
    if (partIds.size > 0) {
      setParts((previous) => previous.filter((item) => !partIds.has(item.id)));
    }
    if (traceIds.size > 0) {
      setTraces((previous) => previous.filter((item) => !traceIds.has(item.id)));
    }
    if (drawingIds.size > 0) {
      setDrawings((previous) => previous.filter((item) => !drawingIds.has(item.id)));
    }
    if (viaIds.size > 0) {
      setVias((previous) => previous.filter((item) => !viaIds.has(item.id)));
    }

    clearSelection();
  }

  function selectedPartIdsForTransform(): string[] {
    const ids = selectedPartIds.length > 0
      ? selectedPartIds
      : selected?.kind === 'part'
        ? [selected.id]
        : [];
    // Locked parts stay put; the server would refuse the whole board write.
    const locked = new Set(parts.filter((part) => part.locked).map((part) => part.id));
    return ids.filter((id) => !locked.has(id));
  }

  /// Lock or release the selected part on the server. The lock is never part
  /// of the debounced board write, so release is always its own changeset.
  async function setSelectedPartLock(locked: boolean) {
    const part = selected?.kind === 'part' ? parts.find((item) => item.id === selected.id) : undefined;
    if (!part) {
      setStatus(uiText('ロックするフットプリントを選択してください', 'Select a footprint to lock'));
      return;
    }
    const label = locked
      ? uiText(`${part.refdes} をロックしました`, `Locked ${part.refdes}`)
      : uiText(`${part.refdes} のロックを解除しました`, `Released ${part.refdes}`);
    try {
      await flushPendingWrite();
      const response = await fetch(`/api/v1/projects/${projectId}/changesets`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          id: `web-part-lock-${Date.now()}`,
          author: 'web',
          operations: [{ op: 'set_part_lock', part_id: part.id, lock: locked ? {} : null }],
          rationale: label,
          created_at: new Date().toISOString(),
        }),
      });
      if (!response.ok) {
        throw new Error(`${response.status} ${await response.text()}`);
      }
      const data = (await response.json()) as { project?: PcbProjectInput };
      if (!data.project?.board) {
        throw new Error('server returned no board');
      }
      setProject?.(data.project);
      applyServerBoard(data.project.board, label, false);
    } catch (error) {
      const message = (error as Error).message;
      setStatus(locked
        ? uiText(`ロックに失敗しました: ${message}`, `Lock failed: ${message}`)
        : uiText(`ロック解除に失敗しました: ${message}`, `Release failed: ${message}`));
    }
  }

  // KiCad-style "R": rotate the selected footprint(s) 90 degrees about their own
  // centre, so the position stays put while orientation advances.
  function rotateSelectedParts(delta = 90) {
    if (selected?.kind === 'text') {
      pushHistory(); setTexts((all) => all.map((t) => t.id === selected.id ? rotateText(t, delta) : t));
      textTool.setSettings((s) => ({ ...s, rotation: (s.rotation + delta + 360) % 360 })); return;
    }
    const ids = selectedPartIdsForTransform();
    if (ids.length === 0) {
      setStatus(uiText('回転するフットプリントを選択してください', 'Select a footprint to rotate.'));
      return;
    }
    const idSet = new Set(ids);
    pushHistory();
    setParts((previous) =>
      previous.map((part) =>
        idSet.has(part.id)
          ? { ...part, rotation: (((part.rotation ?? 0) + delta) % 360 + 360) % 360 }
          : part,
      ),
    );
    setStatus(uiText(`${delta}° 回転しました`, `Rotated ${delta}°`));
  }

  // KiCad-style "F": flip the selected footprint(s) to the opposite board side.
  function flipSelectedParts() {
    const ids = selectedPartIdsForTransform();
    if (ids.length === 0) {
      setStatus(uiText('裏返すフットプリントを選択してください', 'Select a footprint to flip.'));
      return;
    }
    const idSet = new Set(ids);
    pushHistory();
    setParts((previous) =>
      previous.map((part) => (idSet.has(part.id) ? { ...part, flipped: !(part.flipped ?? false) } : part)),
    );
    setStatus(uiText('反対面へ裏返しました', 'Flipped to the opposite side.'));
  }

  return { deleteSelectedItem, setSelectedPartLock, rotateSelectedParts, flipSelectedParts };
}
