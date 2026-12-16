import { describeFailure } from '../common/messages';
import { useText } from '../common/language';
import { useEffect, useMemo, useRef } from 'react';
import type { BoardDto } from './boardSync';
import type { PcbControllerParams } from './types';
import type { usePcbBoardState } from './usePcbBoardState';
import type { usePcbSelectionInteraction } from './usePcbSelectionInteraction';

type Params = Pick<PcbControllerParams, 'projectId' | 'project'>
  & Pick<ReturnType<typeof usePcbBoardState>, 'applyServerBoard' | 'mergeServerBoardParts'>
  & Pick<ReturnType<typeof usePcbSelectionInteraction>, 'retainSelectedPart'>
  & { enabled?: boolean; hydrated: boolean; setStatus: (status: string) => void };

/** Synchronizes schematic parts while keeping automatic refresh read-only. */
export function usePcbSchematicSync({ projectId, project, hydrated, applyServerBoard, mergeServerBoardParts, retainSelectedPart, setStatus, enabled = true }: Params) {
  const uiText = useText();
  async function syncPartsFromSchematic(strategy: 'replace' | 'merge' = 'replace', options?: { apply?: boolean }) {
    if (!project?.schematic) {
      setStatus(uiText('同期をスキップしました: プロジェクトのデータがまだ読み込まれていません', 'Sync skipped. The project has not loaded yet.'));
      return;
    }
    const apply = options?.apply !== false;
    try {
      const response = await fetch(`/api/v1/projects/${projectId}/board/sync-from-schematic`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ strategy, apply, parts_only: !apply && strategy === 'merge' }),
      });
      if (!response.ok) {
        throw new Error(`${response.status} ${await response.text()}`);
      }
      const result = (await response.json()) as {
        added: number;
        kept: number;
        removed: number;
        traces_pruned: number;
        applied: boolean;
        board: BoardDto;
      };
      const status = uiText(`同期: +${result.added} / 維持 ${result.kept} / -${result.removed}`, `Synced: +${result.added} / kept ${result.kept} / -${result.removed}`)
        + (result.traces_pruned > 0 ? uiText(`（配線削除 ${result.traces_pruned}）`, ` (tracks removed: ${result.traces_pruned})`) : '');
      if (result.applied) {
        // The server wrote it, so the editor takes the board it wrote.
        applyServerBoard(result.board, status);
      } else {
        // Nothing was written, so only the parts are adopted — and not one that
        // is being dragged right now, which would jump back to where the server
        // still has it. The copper on screen is left alone.
        if (result.added > 0 || result.removed > 0 || JSON.stringify(result.board.parts) !== JSON.stringify(project.board?.parts)) {
          mergeServerBoardParts(result.board, status);
        }
      }
      retainSelectedPart((partId) => (result.board.parts ?? []).some((part) => part.id === partId));
    } catch (error) {
      setStatus(uiText(`回路図から同期できませんでした: ${describeFailure('ja', error)}`, `Could not sync from schematic: ${describeFailure('en', error)}`));
    }
  }

  // Layout/autosave and the live project subscription replace the `project`
  // object often. Only a circuit change can alter the board-part projection;
  // using object identity here repeatedly issued merge requests, which in turn
  // held the project write lock long enough to starve an interactive preview.
  const automaticSyncSignature = useMemo(() => {
    const schematic = project?.schematic;
    if (!schematic) return null;
    const components = schematic.components
      .map((component) => `${component.id}:${component.refdes}:${component.footprint_ref ?? ''}:${component.symbol_ref ?? ''}`)
      .join('|');
    const nets = schematic.nets
      .map((net) => `${net.name}:${[...net.pins].sort().join(',')}`)
      .sort()
      .join('|');
    return `${projectId}::${components}::${nets}`;
  }, [projectId, project?.schematic]);
  const syncedCircuitSignatureRef = useRef<string | null>(null);

  useEffect(() => {
    if (!enabled || !hydrated || !automaticSyncSignature || syncedCircuitSignatureRef.current === automaticSyncSignature) {
      return;
    }
    syncedCircuitSignatureRef.current = automaticSyncSignature;

    // Keep existing traces/vias across page remounts, and do not write: the
    // destructive replace stays on the explicit manual sync.
    void syncPartsFromSchematic('merge', { apply: false });
    // `syncPartsFromSchematic` is intentionally excluded: its identity tracks
    // render-local callbacks, not a circuit change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled, hydrated, automaticSyncSignature]);

  return { syncPartsFromSchematic };
}
