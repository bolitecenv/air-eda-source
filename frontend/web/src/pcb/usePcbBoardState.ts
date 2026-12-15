import { readBoardSnapshot, snapshotHeaders, sameBoardContext } from '../project/boardSnapshot';
import { prepareBoardEdits } from './boardEdits';
import { useText } from '../common/language';
import { useEffect, useMemo, useRef, useState } from 'react';
import { boardToPcbState, pcbStateToBoard, type BoardDto, type PcbEditorState, type BoardTextDto } from './boardSync';
import { useBoardConnectivity } from './useBoardConnectivity';
import { useBoardPads } from './useBoardPads';
import { usePcbBoardRender } from './usePcbBoardRender';
import { isEditableText, translateText } from './rendering/pcbText';
import type {
  PcbNetSettings,
  PcbPart,
  PcbProjectInput,
  PcbSelected,
  PcbSegment,
  PcbVia,
  PcbZone,
} from './types';
import { updateSegmentEndpoint, type RoutingSegment, type SegmentEndpoint } from '../common/routing';

type Point = { x: number; y: number };

function partPositionMap(parts: readonly PcbPart[]): Map<string, Point> {
  const positions = new Map<string, Point>();
  for (const part of parts) {
    const position = { x: part.x, y: part.y };
    positions.set(part.id, position);
  }
  return positions;
}

function boardStatus(prefix: string, board: BoardDto): string {
  const mapped = boardToPcbState(board);
  return `${prefix}: ${mapped.parts.length} parts, ${mapped.traces.length} traces, ${mapped.vias.length} vias${mapped.zones.length ? `, ${mapped.zones.length} pour(s)` : ''}`;
}

/**
 * The project board is server-owned. This hook owns its editable mirror,
 * adoption/merge semantics, debounce write-back, and refresh revisions for the
 * backend-derived pads, connectivity and render model.
 */
export function usePcbBoardState({
  projectId,
  project,
  hydrated,
  layerCount,
  setLayerCount,
  clearDrcResults,
  setStatus,
}: {
  projectId: string;
  project: PcbProjectInput;
  hydrated: boolean;
  layerCount: number;
  setLayerCount: (count: number) => void;
  clearDrcResults: () => void;
  setStatus: (status: string) => void;
}) {
  const text = useText();
  const [texts, setTexts] = useState<BoardTextDto[]>([]);
  const [parts, setParts] = useState<PcbPart[]>([]);
  const [traces, setTraces] = useState<PcbSegment[]>([]);
  const [drawings, setDrawings] = useState<PcbSegment[]>([]);
  const [vias, setVias] = useState<PcbVia[]>([]);
  const [zones, setZones] = useState<PcbZone[]>([]);
  const [unfilledZones, setUnfilledZones] = useState<PcbZone[]>([]);
  const [netSettings, setNetSettings] = useState<PcbNetSettings>({});
  const dirtyRef = useRef(false);
  const editSequenceRef = useRef(0);
  const historyTokenRef = useRef<string | null>(null);
  const autosaveDelay = useRef(100);
  const autosaveTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const baseRef = useRef<{ raw: BoardDto; view: BoardDto } | null>(null);
  const missedSync = useRef(false);
  const activeProject = useRef(projectId);
  useEffect(() => {
    activeProject.current = projectId;
    return () => { activeProject.current = ''; };
  }, [projectId]);
  const latestBoardRef = useRef<BoardDto>({});
  // The debounced board sync and an Undo/Redo request must retain their
  // ordering. A shortcut pressed immediately after a drag waits for this.
  const inFlightWriteRef = useRef<Promise<BoardDto> | null>(null);
  const lastSavedPartsRef = useRef<Map<string, Point>>(new Map());
  // Reuse the exact normalized arrays when an edit only changes lettering.
  // A schematic projection or copper edit replaces the affected state references.
  type Geometry = Parameters<typeof pcbStateToBoard>[0];
  const cachedGeometry = useRef<{ inputs: Geometry; view: BoardDto } | null>(null);
  function geometryView(inputs: Geometry) {
    const cached = cachedGeometry.current;
    if (cached && cached.inputs.parts === inputs.parts && cached.inputs.vias === inputs.vias &&
        cached.inputs.traces === inputs.traces && cached.inputs.drawings === inputs.drawings &&
        cached.inputs.zones === inputs.zones && cached.inputs.netSettings === inputs.netSettings &&
        cached.inputs.layerCount === inputs.layerCount) return cached.view;
    const view = pcbStateToBoard(inputs);
    cachedGeometry.current = { inputs, view };
    return view;
  }
  const [boardRevision, setBoardRevision] = useState(0);

  const connection = useBoardConnectivity(projectId, boardRevision);
  const boardPads = useBoardPads(projectId, boardRevision);
  const {
    pourRender,
    pourEntries,
    silkRender,
    silkRenderLive,
    copperGraphicsLive,
    maskRender,
    boardOutline,
    outlinePath,
    refreshRender,
  } = usePcbBoardRender({ projectId, parts });
  const serverBoard = (project as { board?: BoardDto } | null)?.board;
  const serverBoardPartCount = serverBoard?.parts?.length ?? 0;

  const rememberSavedParts = (partsList: readonly PcbPart[]) => {
    lastSavedPartsRef.current = partPositionMap(partsList);
  };
  const refreshDerivedBoardData = () => {
    setBoardRevision((previous) => previous + 1);
    void refreshRender();
  };

  const markDirty = (gestureToken?: string) => {
    clearDrcResults();
    dirtyRef.current = true;
    editSequenceRef.current += 1;
    // Coalesce moves during an ongoing gesture. A discrete placement already
    // has final geometry and can be submitted sooner.
    autosaveDelay.current = gestureToken ? 100 : 50;
    historyTokenRef.current = gestureToken ?? crypto.randomUUID();
  };

  const cancelAutosave = () => {
    if (autosaveTimerRef.current !== null) clearTimeout(autosaveTimerRef.current);
    autosaveTimerRef.current = null;
  };

  /** Translate one selected board object, or the whole marquee selection together. */
  const translateSelectedItem = (
    selected: Exclude<PcbSelected, null>,
    selectedItems: readonly Exclude<PcbSelected, null>[],
    dx: number,
    dy: number,
  ) => {
    const inGroup = selectedItems.some((item) => item.kind === selected.kind && item.id === selected.id);
    const targets = inGroup ? selectedItems : [selected];
    const partIds = new Set(targets.filter((item) => item.kind === 'part').map((item) => item.id));
    const traceIds = new Set(targets.filter((item) => item.kind === 'trace').map((item) => item.id));
    const drawingIds = new Set(targets.filter((item) => item.kind === 'drawing').map((item) => item.id));
    const viaIds = new Set(targets.filter((item) => item.kind === 'via').map((item) => item.id));
    const textIds = new Set(targets.filter((item) => item.kind === 'text').map((item) => item.id));

    if (partIds.size > 0) {
      setParts((previous) => previous.map((part) => (
        partIds.has(part.id) && !part.locked ? { ...part, x: part.x + dx, y: part.y + dy } : part
      )));
    }
    if (textIds.size > 0) {
      setTexts((previous) => previous.map((text) => (
        textIds.has(text.id) ? translateText(text, dx, dy) : text
      )));
    }
    if (traceIds.size > 0) {
      setTraces((previous) => previous.map((trace) => (
        traceIds.has(trace.id)
          ? { ...trace, x1: trace.x1 + dx, y1: trace.y1 + dy, x2: trace.x2 + dx, y2: trace.y2 + dy }
          : trace
      )));
    }
    if (drawingIds.size > 0) {
      setDrawings((previous) => previous.map((drawing) => (
        drawingIds.has(drawing.id)
          ? { ...drawing, x1: drawing.x1 + dx, y1: drawing.y1 + dy, x2: drawing.x2 + dx, y2: drawing.y2 + dy }
          : drawing
      )));
    }
    if (viaIds.size > 0) {
      setVias((previous) => previous.map((via) => (
        viaIds.has(via.id) ? { ...via, x: via.x + dx, y: via.y + dy } : via
      )));
    }
  };

  /** Move one editable segment endpoint and invalidate any completed route edge. */
  const moveSegmentEndpoint = (
    target: { kind: 'trace' | 'drawing'; id: string; endpoint: SegmentEndpoint },
    point: Point,
  ) => {
    if (target.kind === 'trace') {
      setTraces((previous) => previous.map((trace) => (
        trace.id === target.id
          ? { ...trace, ...updateSegmentEndpoint(trace as RoutingSegment, target.endpoint, point) }
          : trace
      )));
      return;
    }
    setDrawings((previous) => previous.map((drawing) => (
      drawing.id === target.id
        ? { ...drawing, ...updateSegmentEndpoint(drawing as RoutingSegment, target.endpoint, point) }
        : drawing
    )));
  };

  /// A `null` status keeps the line as it is: adopting the server's echo of
  /// an edit must not replace what that edit just reported.
  const announcedSyncRef = useRef(false);
  const applyServerBoard = (board: BoardDto, status: string | null, recordHistory = true, lettersOnly = false) => {
    const previous = baseRef.current;
    if (lettersOnly && previous && sameBoardContext(previous.raw, board) &&
        (previous.raw.texts === board.texts ||
          JSON.stringify(previous.raw.texts?.filter(t => !isEditableText(t)) ?? []) ===
          JSON.stringify(board.texts?.filter(t => !isEditableText(t)) ?? []))) {
      cancelAutosave();
      if (recordHistory) clearDrcResults();
      const view = { ...previous.view, texts: board.texts ?? [] };
      baseRef.current = { raw: board, view };
      latestBoardRef.current = view;
      setTexts(view.texts!);
      dirtyRef.current = false;
      editSequenceRef.current++;
      historyTokenRef.current = null;
      if (status !== null) setStatus(status);
      return;
    }
    const mapped = boardToPcbState(board);
    const view = { ...geometryView({ ...mapped, layerCount: board.layer_count }), texts: mapped.texts };
    baseRef.current = { raw: board, view };
    latestBoardRef.current = view;
    cancelAutosave();
    editSequenceRef.current += 1;
    historyTokenRef.current = null;
    if (recordHistory) clearDrcResults();
    setTexts(mapped.texts);
    setParts(mapped.parts);
    setTraces(mapped.traces);
    setDrawings(mapped.drawings);
    setVias(mapped.vias);
    setZones(mapped.zones);
    setUnfilledZones(mapped.unfilledZones);
    setNetSettings(mapped.netSettings);
    if (typeof board.layer_count === 'number' && board.layer_count >= 2) {
      setLayerCount(board.layer_count);
    }
    rememberSavedParts(mapped.parts);
    dirtyRef.current = false;
    if (status !== null) setStatus(status);
    refreshDerivedBoardData();
  };

  /**
   * Take the server's parts, except the ones being dragged right now: those
   * would jump back to where the server still has them. Returns how many were
   * held back.
   */
  const adoptServerParts = (mapped: PcbEditorState): number => {
    rememberSavedParts(mapped.parts);
    // A schematic sync can enrich the occurrence key on imported footprints.
    // The board ID survives that enrichment, including for repeated instances.
    const serverIds = new Set(mapped.parts.map(part => part.id));
    const inFlightKeys = new Set<string>();
    for (const part of parts) {
      const key = part.id;
      const saved = lastSavedPartsRef.current.get(key);
      if (saved && (saved.x !== part.x || saved.y !== part.y)) inFlightKeys.add(key);
    }

    setParts((previous) => {
      const previousByKey = new Map(previous.map((part) => [part.id, part]));
      const merged = mapped.parts.map((serverPart) => {
        const key = serverPart.id;
        return inFlightKeys.has(key) ? previousByKey.get(key) ?? serverPart : serverPart;
      });
      for (const local of previous) {
        const key = local.id;
        if (!serverIds.has(key)) {
          merged.push(local);
        }
      }
      return merged;
    });
    return inFlightKeys.size;
  };

  /** Parts only: the copper on screen is left exactly as it is. */
  const mergeServerBoardParts = (board: BoardDto, status: string): number => {
    if (dirtyRef.current || inFlightWriteRef.current) return 0;
    // A read-only schematic projection leaves the persisted copper, pads and
    // render model intact. The board revision refreshes them after an actual edit.
    const inFlight = adoptServerParts(boardToPcbState({ parts: board.parts }));
    setStatus(status);
    return inFlight;
  };

  // Save callbacks can outlive their render while another writer is in flight.
  latestBoardRef.current = useMemo(() =>
    ({ ...geometryView({ parts, traces, drawings, vias, netSettings, zones, layerCount }), texts }),
  [parts, traces, drawings, vias, netSettings, zones, texts, layerCount]);

  const syncTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => {
    if (syncTimer.current !== null) clearTimeout(syncTimer.current);
    syncTimer.current = null;
  }, [projectId]);

  const scheduleMissedSync = () => {
    if (!missedSync.current || syncTimer.current !== null) return;
    // A revision broadcast often supplies this board during a simultaneous save.
    syncTimer.current = setTimeout(() => {
      syncTimer.current = null;
      if (!dirtyRef.current && activeProject.current === projectId) void refreshMissedSync();
    }, 100);
  };
  const refreshMissedSync = async () => {
    if (!missedSync.current) return;
    const sequence = editSequenceRef.current;
    try {
      const base = baseRef.current;
      const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}`, { headers: snapshotHeaders(base?.raw) });
      if (!response.ok) return;
      const board = await readBoardSnapshot(response, base?.raw);
      if (activeProject.current === projectId && sequence === editSequenceRef.current && !dirtyRef.current) {
        missedSync.current = false;
        applyServerBoard(board, null, false, true);
      }
    } catch {
      // The write was acknowledged. The next revision or save can retry the read.
    }
  };

  /** Serialize saves; an earlier response cannot acknowledge a later edit. */
  const persistCurrentBoard = (): Promise<BoardDto> => {
    cancelAutosave();
    const previous = inFlightWriteRef.current;
    const request = (async () => {
      if (previous) await previous;
      const base = baseRef.current;
      if (!base || activeProject.current !== projectId) throw new Error('PCB is not loaded');
      const board = latestBoardRef.current;
      const sequence = editSequenceRef.current;
      const { edits, written } = prepareBoardEdits(base.raw, base.view, board);
      if (!Object.keys(edits).length) {
        dirtyRef.current = false;
        scheduleMissedSync();
        return baseRef.current?.raw ?? base.raw;
      }
      dirtyRef.current = true;
      const token = historyTokenRef.current;
      const query = token ? `?history_token=${encodeURIComponent(token)}` : '';
      const path = `/api/v1/projects/${encodeURIComponent(projectId)}`;
      const response = await fetch(path + '/board' + query, {
        method: 'PATCH',
        headers: { 'Content-Type': 'application/json', ...snapshotHeaders(base.raw) },
        body: JSON.stringify(edits),
      });
      if (response.status === 409) {
        const { error } = await response.json();
        const message = text('編集が競合しました。未保存の編集を確認してから基板を再読み込みしてください。',
          'Conflicting PCB edit. Review your unsaved changes before reloading the board.');
        throw new Error(`${message} (${error})`);
      }
      if (!response.ok) throw new Error(`${response.status} ${await response.text()}`);
      const saved = await readBoardSnapshot(response, base.raw);
      if (activeProject.current !== projectId || baseRef.current !== base) return saved;
      if (sequence !== editSequenceRef.current) {
        // A second gesture is already on screen. Advance only our own changes;
        // unrelated remote records are still absent from this canvas snapshot.
        baseRef.current = { raw: written, view: board };
        return saved;
      }
      applyServerBoard(saved, null, false, Object.keys(edits).every(key => key === 'texts'));
      scheduleMissedSync();
      performance.clearMarks('air-eda:pcb-save-complete');
      performance.mark('air-eda:pcb-save-complete');
      return saved;
    })();
    inFlightWriteRef.current = request;
    void request.then(
      () => { if (inFlightWriteRef.current === request) inFlightWriteRef.current = null; },
      () => { if (inFlightWriteRef.current === request) inFlightWriteRef.current = null; },
    );
    return request;
  };

  /** Cancel queued autosaves and settle every edit before traversing history. */
  const flushPendingWrite = async (): Promise<void> => {
    cancelAutosave();
    await inFlightWriteRef.current;
    while (dirtyRef.current) await persistCurrentBoard();
  };

  /** Discard local edits that were never accepted by the server and restore the last synced board. */
  const revertUnsavedBoard = (status: string): boolean => {
    if (!dirtyRef.current || !baseRef.current) return false;
    applyServerBoard(baseRef.current.raw, status, false);
    scheduleMissedSync();
    return true;
  };

  const finishBoardGesture = () => {
    if (!dirtyRef.current) return;
    void persistCurrentBoard().catch((error) => {
      setStatus(text(`プロジェクトに保存できませんでした: ${(error as Error).message}`, `Failed to save to project: ${(error as Error).message}`));
    });
  };

  useEffect(() => {
    if (!serverBoard || !hydrated) return;
    if (dirtyRef.current) {
      // Keep the working copy and its original preconditions together.
      missedSync.current = true;
      return;
    }
    // The first sync says what was loaded. Later ones are mostly the echo of
    // this editor's own edit, whose result is already on the status line.
    missedSync.current = false;
    applyServerBoard(serverBoard, announcedSyncRef.current ? null : boardStatus('Synced from server', serverBoard), true, true);
    announcedSyncRef.current = true;
    // Only a server board or hydration transition should adopt the external board.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [serverBoard, hydrated]);

  useEffect(() => {
    if (!hydrated || !dirtyRef.current) return;
    const timer = setTimeout(() => {
      autosaveTimerRef.current = null;
      if (!dirtyRef.current) return;
      void persistCurrentBoard().catch((error) => {
        setStatus(text(`プロジェクトに保存できませんでした: ${(error as Error).message}`, `Failed to save to project: ${(error as Error).message}`));
      });
    }, autosaveDelay.current);
    autosaveTimerRef.current = timer;
    return () => {
      clearTimeout(timer);
      if (autosaveTimerRef.current === timer) autosaveTimerRef.current = null;
    };
    // A write occurs only after an edit; do not restart the debounce for status callbacks.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [parts, traces, drawings, vias, netSettings, zones, texts, layerCount, hydrated, projectId]);

  const loadFromProjectBoard = async () => {
    if (!serverBoard) {
      setStatus(text(
        'このプロジェクトにはまだ基板レイアウトがありません（API/MCP で作成してから Load してください）',
        'This project does not have a board layout yet (create it via API/MCP and click Load)',
      ));
      return;
    }
    try {
      await inFlightWriteRef.current?.catch(() => {});
      const sequence = editSequenceRef.current;
      const response = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}`);
      if (!response.ok) throw new Error(String(response.status));
      const board = await readBoardSnapshot(response);
      if (sequence === editSequenceRef.current && activeProject.current === projectId) {
        missedSync.current = false;
        applyServerBoard(board, boardStatus('Loaded from project', board));
      }
    } catch (error) { setStatus(`Could not reload board: ${(error as Error).message}`); }
  };

  const saveToProjectBoard = async () => {
    setStatus(text('基板をプロジェクトに保存しています…', 'Saving board to project…'));
    try {
      const board = await persistCurrentBoard();
      setStatus(text(
        `プロジェクトに保存しました: 部品 ${board.parts?.length ?? 0}、配線 ${board.traces?.length ?? 0}`,
        `Saved to project: ${board.parts?.length ?? 0} parts, ${board.traces?.length ?? 0} traces`,
      ));
    } catch (error) {
      setStatus(text(`プロジェクトに保存できませんでした: ${(error as Error).message}`, `Failed to save to project: ${(error as Error).message}`));
    }
  };

  const markBoardPersisted = (savedParts = parts) => {
    dirtyRef.current = false;
    rememberSavedParts(savedParts);
    setBoardRevision((previous) => previous + 1);
  };

  return {
    texts,
    setTexts,
    parts,
    setParts,
    traces,
    setTraces,
    drawings,
    setDrawings,
    vias,
    setVias,
    zones,
    setZones,
    unfilledZones,
    netSettings,
    setNetSettings,
    markDirty,
    finishBoardGesture,
    translateSelectedItem,
    moveSegmentEndpoint,
    applyServerBoard,
    mergeServerBoardParts,
    loadFromProjectBoard,
    persistCurrentBoard,
    flushPendingWrite,
    revertUnsavedBoard,
    saveToProjectBoard,
    markBoardPersisted,
    boardRevision,
    artworks: baseRef.current ? baseRef.current.raw.artworks : serverBoard?.artworks,
    serverBoard,
    serverBoardPartCount,
    connection,
    boardPads,
    pourRender,
    pourEntries,
    silkRender,
    silkRenderLive,
    copperGraphicsLive,
    maskRender,
    boardOutline,
    outlinePath,
    refreshRender,
  };
}
