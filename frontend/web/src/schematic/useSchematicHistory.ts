import { describeFailure } from '../common/messages';
import type { LocalizedMessage } from '../common/language';
import { useCallback, useEffect, useRef } from 'react';
import type { LayoutHistoryAdapter } from './schematicLayoutHistory';
import type { SchematicModuleDto, SchematicProjectDto } from './types';
import type { useSchematicLayout } from './useSchematicLayout';

type Params = Pick<ReturnType<typeof useSchematicLayout>, 'forgetPendingWrite' | 'flushLayoutWrite'> & {
  projectId: string;
  stateScopeKey: string;
  circuitModuleId: string | null;
  setProject: (project: SchematicProjectDto) => void;
  onSheetChanged: () => void;
  onChildCircuitCommitted?: (moduleId: string) => void | Promise<void>;
  setBusy: (busy: boolean) => void;
  setStatus: (status: LocalizedMessage) => void;
};

/** Owns history tokens and server history adoption. Call before layout hydration. */
export function useSchematicHistory({
  projectId, stateScopeKey, circuitModuleId, setProject, onSheetChanged,
  onChildCircuitCommitted, setBusy, setStatus, forgetPendingWrite, flushLayoutWrite,
}: Params) {
  const layoutHistoryAdapterRef = useRef<LayoutHistoryAdapter | null>(null);
  // Server-side undo coalesces consecutive layout write-backs that share a
  // history token into one step, so a drag becomes a single undo instead of one
  // per 600ms write. A fresh token is minted at every action boundary
  // (`pushHistory`), and layout write-backs echo it back.
  const historyTokenRef = useRef(`init-${Date.now()}`);
  useEffect(() => {
    layoutHistoryAdapterRef.current = null;
    historyTokenRef.current = `init-${Date.now()}`;
  }, [stateScopeKey]);

  const registerLayoutHistoryAdapter = useCallback((adapter: LayoutHistoryAdapter) => {
    layoutHistoryAdapterRef.current = adapter;
    return () => {
      if (layoutHistoryAdapterRef.current === adapter) {
        layoutHistoryAdapterRef.current = null;
      }
    };
  }, []);
  /// Open a new undo step on the server. Layout write-backs carry this token,
  /// and consecutive writes sharing one coalesce into a single step — so a drag
  /// undoes as one gesture rather than pixel by pixel.
  function pushHistory() {
    historyTokenRef.current = `edit-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
  }

  /// Adopt the project the server produced for an undo/redo. The backend owns
  /// the restored state, so this only re-seeds the editor's local view of it:
  /// placements hydrate from the layout, and labels/page are restored
  /// without being posted back (a post would mint a new undo step and break
  /// redo).
  async function adoptServerProject(project: SchematicProjectDto) {
    // Undo and redo replace the whole project, so a write still in flight no
    // longer describes anything: waiting for its echo would reject the layout
    // that was just restored.
    forgetPendingWrite();
    setProject(project);
    onSheetChanged();
    if (circuitModuleId) {
      await onChildCircuitCommitted?.(circuitModuleId);
    }
    // The response carries the full root project; a child module's layout lives
    // under its module id rather than the projected top-level sheet layout.
    const root = project as SchematicProjectDto & {
      schematic: {
        modules?: Record<string, { layout?: SchematicModuleDto['layout'] }>;
      };
    };
    const layout = circuitModuleId
      ? root.schematic.modules?.[circuitModuleId]?.layout
      : project.schematic.layout;
    if (layoutHistoryAdapterRef.current && layout) {
      await layoutHistoryAdapterRef.current.apply(
        {
          labels: layout.labels ?? {},
          page: layout.page ?? null,
          annotations: layout.annotations ?? {},
        },
        { persist: false },
      );
    }
  }

  /// Undo and redo are the server's. Every edit — from this editor, the HTTP
  /// API or MCP — goes through the same ChangeSet engine, and the server keeps
  /// the history and computes each inverse, so walking back is the same
  /// operation no matter who made the edit. The editor only adopts the project
  /// it gets back. A local snapshot stack here would be a second, disagreeing
  /// history of the same design.
  async function undoRedo(direction: 'undo' | 'redo') {
    const labels = direction === 'undo'
      ? { done: { ja: '元に戻しました', en: 'Undone.' }, empty: { ja: '取り消せる操作がありません', en: 'Nothing to undo.' } }
      : { done: { ja: 'やり直しました', en: 'Redone.' }, empty: { ja: 'やり直せる操作がありません', en: 'Nothing to redo.' } };

    setBusy(true);
    try {
      // A drag's layout write is debounced. Commit it before walking history
      // so Ctrl/Cmd+Z immediately after a drop targets that edit.
      await flushLayoutWrite();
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
        project?: SchematicProjectDto;
        applied_changeset_id?: string;
      };
      if (!data.project) {
        throw new Error('サーバーがプロジェクトを返しませんでした');
      }
      historyTokenRef.current = `${direction}-${Date.now()}`;
      await adoptServerProject(data.project);
      setStatus(data.applied_changeset_id ? labels.done : labels.empty);
    } catch (error) {
      setStatus({ ja: `エラー: ${direction} に失敗しました — ${describeFailure('ja', error)}`, en: `${direction} failed — ${describeFailure('en', error)}` });
    } finally {
      setBusy(false);
    }
  }

  const undo = () => undoRedo('undo');
  const redo = () => undoRedo('redo');

  return { pushHistory, adoptServerProject, undo, redo, registerLayoutHistoryAdapter, historyToken: () => historyTokenRef.current };
}
