import { useRef } from 'react';
import type { PcbControllerParams, PcbProjectInput } from './types';
import type { usePcbBoardState } from './usePcbBoardState';

type Params = Pick<PcbControllerParams, 'projectId' | 'setProject'>
  & Pick<ReturnType<typeof usePcbBoardState>, 'markDirty' | 'flushPendingWrite' | 'revertUnsavedBoard' | 'applyServerBoard'>
  & { setStatus: (status: string) => void };

/** Serializes server undo/redo behind pending board writes. */
export function usePcbHistory({ projectId, setProject, markDirty, flushPendingWrite, revertUnsavedBoard, applyServerBoard, setStatus }: Params) {
  function pushHistory() {
    markDirty();
  }

  /// Undo and redo are the server's. Board edits are pushed as ChangeSets, so
  /// the server has the history and computes each inverse — the same one an MCP
  /// agent's edit would get. The editor adopts the board it gets back. Keeping a
  /// local snapshot stack too would give the same board two histories that
  /// disagree the moment anything edits it from outside this tab.
  async function performUndoRedo(direction: 'undo' | 'redo') {
    const label = direction === 'undo' ? 'Undo' : 'Redo';
    try {
      // Board writes are debounced; ensure the edit exists in server history
      // before Ctrl/Cmd+Z or Ctrl+Y asks the server to traverse it.
      try {
        await flushPendingWrite();
      } catch (flushError) {
        // If an unsaved drag was rejected by server validation (e.g. 422 copper
        // collision), Undo must still unwind that rejected local edit back to
        // the last accepted board rather than trapping the operator in a 422 loop.
        if (direction === 'undo' && revertUnsavedBoard('Undo')) {
          return;
        }
        throw flushError;
      }
      // Written out rather than interpolated: a URL whose route name is a
      // variable cannot be found by grepping for the endpoint, and the
      // contract test reads these sources to check the routes still exist.
      const url = direction === 'undo'
        ? `/api/v1/projects/${projectId}/undo`
        : `/api/v1/projects/${projectId}/redo`;
      const response = await fetch(url, { method: 'POST' });
      if (!response.ok) {
        throw new Error(`${response.status} ${await response.text()}`);
      }
      const data = (await response.json()) as {
        project?: PcbProjectInput;
        applied_changeset_id?: string;
      };
      if (!data.project?.board) {
        throw new Error('server returned no board');
      }
      setProject?.(data.project);
      applyServerBoard(
        data.project.board,
        data.applied_changeset_id ? label : `Nothing to ${direction}`,
        false,
      );
    } catch (error) {
      setStatus(`${label} failed: ${(error as Error).message}`);
    }
  }

  const historyQueueRef = useRef<Promise<void>>(Promise.resolve());
  function undoRedo(direction: 'undo' | 'redo') {
    const request = historyQueueRef.current.then(() => performUndoRedo(direction));
    historyQueueRef.current = request.catch(() => { });
    return request;
  }

  const undo = () => undoRedo('undo');
  const redo = () => undoRedo('redo');

  return { pushHistory, undo, redo };
}
