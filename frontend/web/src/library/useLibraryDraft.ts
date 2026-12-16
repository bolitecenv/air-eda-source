import { localText, localized } from '../common/catalog';
import type { Language, LocalizedMessage } from '../common/language';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { SERVER_MESSAGE, type LibraryKind } from './libraryEditorConfig';

export type RenderNode = {
  id?: string;
  tag?: string;
  kind?: string;
  attrs?: Record<string, string | number | boolean | undefined | null>;
  text?: string;
};

export type EditorIssue = { severity: string; code: string; message: string; item_id?: string };
export type LibraryItem = Record<string, unknown> & { id: string; kind: string };

export type LibraryDocument = {
  id: string;
  name: string;
  kind: LibraryKind;
  grid: number;
  revision?: number;
  validation?: EditorIssue[];
  items?: LibraryItem[];
  /** Geometry, hit targets and labels all come from the server's render model. */
  render?: { items?: RenderNode[]; view_box?: [number, number, number, number] };
};

export type Pointer = { client_x: number; client_y: number };
export type View = { rect: DOMRect; viewBox: [number, number, number, number]; grid: number; snap: boolean };

export type CommandOptions = {
  pointer?: Pointer;
  start?: Pointer;
  ids?: string[];
  /// Act on whatever is selected when this command's turn comes.
  selected?: boolean;
  item?: Record<string, unknown>;
  patch?: Record<string, unknown>;
  /// `none` folds the change into the previous undo step (the clicks that
  /// build one polygon are one step).
  history?: 'push' | 'none';
};

type Answer = { document: LibraryDocument; selection: string[]; changed: boolean };
type Say = (text: LocalizedMessage, tone?: 'info' | 'ok' | 'error') => void;

type DraftState = {
  saved: LibraryDocument | null;
  draft: LibraryDocument | null;
  past: LibraryDocument[];
  future: LibraryDocument[];
};

const EMPTY: DraftState = { saved: null, draft: null, past: [], future: [] };
const HISTORY_LIMIT = 200;

/// Drafts outlive the editor component: switching to another page and back
/// must not throw away unsaved work. One per library (symbols, footprints).
const drafts = new Map<string, DraftState>();

function isDirty(state: DraftState): boolean {
  if (!state.draft || !state.saved || state.draft === state.saved) return false;
  return state.draft.name !== state.saved.name
    || JSON.stringify(state.draft.items) !== JSON.stringify(state.saved.items);
}

if (typeof window !== 'undefined') {
  window.addEventListener('beforeunload', (event) => {
    if ([...drafts.values()].some(isDirty)) event.preventDefault();
  });
}

export function libraryError(language: Language, message: string) {
  const key = SERVER_MESSAGE.get(message);
  return key ? localText(language, key) : message;
}

async function readError(response: Response): Promise<string> {
  try {
    const body = await response.json() as { error?: string };
    if (typeof body.error === 'string' && body.error) return body.error;
  } catch { /* not JSON */ }
  return `HTTP ${response.status}`;
}

/// The editor's document as a draft: every edit is computed by the server
/// against the draft the editor sends, and nothing reaches the library until
/// `save`. Undo and redo walk the history of drafts.
///
/// Previews (a drag in progress, the free end of a line being drawn) are kept
/// apart from the draft and are disposable. Commits are queued and applied in
/// order; cancelling one would lose an edit.
export function useLibraryDraft(base: string, say: Say, view: () => View | null) {
  const [state, setState] = useState<DraftState>(() => drafts.get(base) ?? EMPTY);
  const [preview, setPreview] = useState<LibraryDocument | null>(null);
  const [selection, setSelectionState] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const stateRef = useRef(state);
  const selectionRef = useRef(selection);
  const previewAbort = useRef<AbortController | null>(null);
  const chain = useRef<Promise<unknown>>(Promise.resolve());
  const epoch = useRef(0);
  const pending = useRef(0);

  const update = useCallback((next: DraftState) => {
    stateRef.current = next;
    drafts.set(base, next);
    setState(next);
  }, [base]);

  // A different library (or project) is a different draft.
  useEffect(() => {
    const restored = drafts.get(base) ?? EMPTY;
    stateRef.current = restored;
    setState(restored);
    setPreview(null);
    setSelection([]);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [base]);

  const setSelection = useCallback((ids: string[]) => {
    selectionRef.current = ids;
    setSelectionState(ids);
  }, []);

  const dirty = useMemo(() => isDirty(state), [state]);

  const run = useCallback(async (action: string, phase: 'preview' | 'commit', options: CommandOptions = {}): Promise<Answer | null> => {
    const id = stateRef.current.draft?.id;
    const v = view();
    if (!id || !v) return null;
    const url = `${base}/${encodeURIComponent(id)}/commands`;
    const body = (ids: string[]) => {
      const draft = stateRef.current.draft!;
      return JSON.stringify({
        action,
        phase,
        viewport: { left: v.rect.left, top: v.rect.top, width: v.rect.width, height: v.rect.height },
        view_box: v.viewBox,
        grid: v.grid,
        snap: v.snap,
        pointer: options.pointer,
        start_pointer: options.start,
        ids,
        item: options.item,
        patch: options.patch,
        document: { name: draft.name, items: draft.items ?? [] },
      });
    };
    const post = (ids: string[], signal?: AbortSignal) =>
      fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: body(ids), signal });

    if (phase === 'preview') {
      if (pending.current > 0) return null;
      previewAbort.current?.abort();
      const controller = new AbortController();
      previewAbort.current = controller;
      const at = epoch.current;
      try {
        const response = await post(options.ids ?? [], controller.signal);
        if (!response.ok) return null;
        const answer = await response.json() as Answer;
        if (controller.signal.aborted || at !== epoch.current) return null;
        setPreview(answer.document);
        return answer;
      } catch {
        return null;
      }
    }

    previewAbort.current?.abort();
    epoch.current += 1;
    pending.current += 1;
    const task = async (): Promise<Answer | null> => {
      try {
        if (!stateRef.current.draft || stateRef.current.draft.id !== id) return null;
        const ids = options.selected ? selectionRef.current : options.ids ?? [];
        if (options.selected && ids.length === 0) return null;
        const response = await post(ids);
        if (!response.ok) {
          setPreview(null);
          if (response.status === 404) say(localized('ui.noItemHere'));
          else {
            const message = await readError(response);
            const key = SERVER_MESSAGE.get(message);
            say(key ? localized(key) : message, 'error');
          }
          return null;
        }
        const answer = await response.json() as Answer;
        setPreview(null);
        setSelection(answer.selection);
        const selectOnly = action === 'set' && options.patch?.interaction === 'select';
        if (!selectOnly && answer.changed) {
          const current = stateRef.current;
          const push = (options.history ?? 'push') === 'push' && current.draft;
          update({
            saved: current.saved,
            draft: answer.document,
            past: push ? [...current.past, current.draft!].slice(-HISTORY_LIMIT) : current.past,
            future: push ? [] : current.future,
          });
          say('');
        }
        return answer;
      } catch (error) {
        say(localized('ui.libraryCommunication', (language) => [libraryError(language, (error as Error).message)]), 'error');
        return null;
      } finally {
        pending.current -= 1;
      }
    };
    const result = chain.current.then(task);
    chain.current = result;
    return result;
  }, [base, say, setSelection, update, view]);

  const clearPreview = useCallback(() => {
    previewAbort.current?.abort();
    epoch.current += 1;
    setPreview(null);
  }, []);

  const load = useCallback((doc: LibraryDocument) => {
    clearPreview();
    setSelection([]);
    update({ saved: doc, draft: doc, past: [], future: [] });
  }, [clearPreview, setSelection, update]);

  const open = useCallback(async (id: string): Promise<LibraryDocument | null> => {
    setBusy(true);
    try {
      const response = await fetch(`${base}/${encodeURIComponent(id)}`);
      if (!response.ok) throw new Error(await readError(response));
      const doc = await response.json() as LibraryDocument;
      load(doc);
      say(localized('ui.opened', doc.name));
      return doc;
    } catch (error) {
      say(localized('ui.libraryOpenError', (language) => [libraryError(language, (error as Error).message)]), 'error');
      return null;
    } finally {
      setBusy(false);
    }
  }, [base, load, say]);

  const create = useCallback(async (id: string, name: string): Promise<LibraryDocument | null> => {
    setBusy(true);
    try {
      const response = await fetch(base, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ id, name: name || undefined }),
      });
      if (!response.ok) throw new Error(await readError(response));
      // Open what the server just created — never whatever happens to be
      // first in a list, which is how edits once landed on another part.
      const doc = await response.json() as LibraryDocument;
      load(doc);
      say(localized('ui.libraryCreated', doc.name), 'ok');
      return doc;
    } catch (error) {
      say(localized('ui.libraryCreateError', (language) => [libraryError(language, (error as Error).message)]), 'error');
      return null;
    } finally {
      setBusy(false);
    }
  }, [base, load, say]);

  const save = useCallback(async (): Promise<boolean> => {
    await chain.current;
    const { draft, saved, past, future } = stateRef.current;
    if (!draft || !saved) return false;
    setBusy(true);
    try {
      const response = await fetch(`${base}/${encodeURIComponent(draft.id)}`, {
        method: 'PUT',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ name: draft.name, items: draft.items ?? [], base_revision: saved.revision ?? 0 }),
      });
      if (!response.ok) {
        const message = await readError(response);
        say(response.status === 409
          ? localized('ui.libraryConflict', (language) => [libraryError(language, message)])
          : localized('ui.librarySaveError', (language) => [libraryError(language, message)]), 'error');
        return false;
      }
      const stored = await response.json() as LibraryDocument;
      setSelection([]);
      // Keep the history: undo after saving gives back the earlier drafts.
      update({ saved: stored, draft: stored, past: [...past, draft].slice(-HISTORY_LIMIT), future });
      say(localized('ui.librarySaved', stored.revision), 'ok');
      return true;
    } catch (error) {
      say(localized('ui.librarySaveError', (language) => [libraryError(language, (error as Error).message)]), 'error');
      return false;
    } finally {
      setBusy(false);
    }
  }, [base, say, setSelection, update]);

  /// Undo, redo and revert take their turn in the edit queue. Applied at once,
  /// an edit still in flight (the last click of a polygon) would land after
  /// the undo and put back what it had just taken away.
  const queue = useCallback((step: () => void) => {
    clearPreview();
    const result = chain.current.then(step);
    chain.current = result;
    return result;
  }, [clearPreview]);

  const undo = useCallback(() => queue(() => {
    const { saved, draft, past, future } = stateRef.current;
    if (!draft || past.length === 0) return;
    setSelection([]);
    update({ saved, draft: past[past.length - 1], past: past.slice(0, -1), future: [draft, ...future] });
    say(localized('ui.libraryUndo'));
  }), [queue, say, setSelection, update]);

  const redo = useCallback(() => queue(() => {
    const { saved, draft, past, future } = stateRef.current;
    if (!draft || future.length === 0) return;
    setSelection([]);
    update({ saved, draft: future[0], past: [...past, draft], future: future.slice(1) });
    say(localized('ui.libraryRedo'));
  }), [queue, say, setSelection, update]);

  /// Throw away the draft and go back to what the library holds.
  const revert = useCallback(() => queue(() => {
    const { saved } = stateRef.current;
    if (saved) load(saved);
  }), [load, queue]);

  /// Leave the editor empty (after the library changed underneath, say).
  const close = useCallback(() => {
    clearPreview();
    setSelection([]);
    update(EMPTY);
  }, [clearPreview, setSelection, update]);

  return {
    /// The newest draft, for code that runs between renders.
    latest: () => stateRef.current.draft,
    /// Resolves once every queued edit has been applied.
    settled: () => chain.current.then(() => undefined),
    saved: state.saved,
    draft: state.draft,
    shown: preview ?? state.draft,
    canUndo: state.past.length > 0,
    canRedo: state.future.length > 0,
    dirty,
    busy,
    selection,
    setSelection,
    run,
    clearPreview,
    open,
    create,
    save,
    undo,
    redo,
    revert,
    close,
  };
}
