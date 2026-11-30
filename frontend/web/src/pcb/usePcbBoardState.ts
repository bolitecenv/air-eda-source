import { useEffect, useRef, useState } from 'react';
import { boardToPcbState, pcbStateToBoard, type BoardDto, type PcbEditorState, type BoardTextDto } from './boardSync';
import { useBoardConnectivity } from './useBoardConnectivity';
import { useBoardPads } from './useBoardPads';
import { usePcbBoardRender } from './usePcbBoardRender';
import { translateText } from './rendering/pcbText';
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

// `component_path` is resolved by the server after older boards are loaded.
// The occurrence/source key survives that enrichment, so it is the stable
// identity for merging a schematic projection into the editable board mirror.
function partMergeKey(part: PcbPart): string {
  return part.sourceKey || part.componentPath || part.componentId;
}

function partPositionMap(parts: readonly PcbPart[]): Map<string, Point> {
  const positions = new Map<string, Point>();
  for (const part of parts) {
    const position = { x: part.x, y: part.y };
    positions.set(partMergeKey(part), position);
    positions.set(part.componentId, position);
    if (part.componentPath) positions.set(part.componentPath, position);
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
  const autosaveTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const latestBoardRef = useRef<BoardDto>({});
  // The debounced board sync and an Undo/Redo request must retain their
  // ordering. A shortcut pressed immediately after a drag waits for this.
  const inFlightWriteRef = useRef<Promise<BoardDto> | null>(null);
  const lastSavedPartsRef = useRef<Map<string, Point>>(new Map());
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
    historyTokenRef.current = gestureToken ?? crypto.randomUUID();
  };

  const cancelAutosave = () => {
    if (autosaveTimerRef.current !== null) clearTimeout(autosaveTimerRef.current);
    autosaveTimerRef.current = null;
  };

  /** Translate one selected board object; footprint groups move together. */
  const translateSelectedItem = (
    selected: Exclude<PcbSelected, null>,
    selectedPartIds: readonly string[],
    dx: number,
    dy: number,
  ) => {
    if (selected.kind === 'part') {
      const movingIds = selectedPartIds.includes(selected.id) ? selectedPartIds : [selected.id];
      setParts((previous) => previous.map((part) => (
        movingIds.includes(part.id) && !part.locked ? { ...part, x: part.x + dx, y: part.y + dy } : part
      )));
      return;
    }
    if (selected.kind === 'text') {
      setTexts((previous) => previous.map((text) => text.id === selected.id ? translateText(text, dx, dy) : text));
      return;
    }
    if (selected.kind === 'trace') {
      setTraces((previous) => previous.map((trace) => (
        trace.id === selected.id
          ? { ...trace, x1: trace.x1 + dx, y1: trace.y1 + dy, x2: trace.x2 + dx, y2: trace.y2 + dy }
          : trace
      )));
      return;
    }
    if (selected.kind === 'drawing') {
      setDrawings((previous) => previous.map((drawing) => (
        drawing.id === selected.id
          ? { ...drawing, x1: drawing.x1 + dx, y1: drawing.y1 + dy, x2: drawing.x2 + dx, y2: drawing.y2 + dy }
          : drawing
      )));
      return;
    }
    setVias((previous) => previous.map((via) => (
      via.id === selected.id ? { ...via, x: via.x + dx, y: via.y + dy } : via
    )));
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
  const applyServerBoard = (board: BoardDto, status: string | null, recordHistory = true) => {
    const mapped = boardToPcbState(board);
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
    const serverByKey = new Map(mapped.parts.map((part) => [partMergeKey(part), part]));
    const inFlightKeys = new Set<string>();
    for (const part of parts) {
      const key = partMergeKey(part);
      const saved = lastSavedPartsRef.current.get(key);
      if (saved && (saved.x !== part.x || saved.y !== part.y)) inFlightKeys.add(key);
    }

    setParts((previous) => {
      const previousByKey = new Map(previous.map((part) => [partMergeKey(part), part]));
      const merged = mapped.parts.map((serverPart) => {
        const key = partMergeKey(serverPart);
        return inFlightKeys.has(key) ? previousByKey.get(key) ?? serverPart : serverPart;
      });
      for (const local of previous) {
        const key = partMergeKey(local);
        if (!serverByKey.has(key) && !merged.some((part) => partMergeKey(part) === key)) {
          merged.push(local);
        }
      }
      return merged;
    });
    return inFlightKeys.size;
  };

  /** Parts only: the copper on screen is left exactly as it is. */
  const mergeServerBoardParts = (board: BoardDto, status: string): number => {
    const inFlight = adoptServerParts(boardToPcbState(board));
    refreshDerivedBoardData();
    setStatus(status);
    return inFlight;
  };

  const mergeServerBoard = (board: BoardDto, status: string): number => {
    const mapped = boardToPcbState(board);
    const inFlight = adoptServerParts(mapped);
    if (!dirtyRef.current) setTexts(mapped.texts);
    setTraces(mapped.traces);
    setDrawings(mapped.drawings);
    setVias(mapped.vias);
    setZones(mapped.zones);
    setUnfilledZones(mapped.unfilledZones);
    setNetSettings(mapped.netSettings);
    refreshDerivedBoardData();
    setStatus(status);
    return inFlight;
  };

  const currentBoard = (): BoardDto => ({
    ...pcbStateToBoard({ parts, traces, drawings, vias, netSettings, zones, texts, layerCount }),
    // Membership and placement envelopes are projected by the server. Sending
    // an old project prop here can reject otherwise valid placement edits.
  });

  // Save/flush callbacks can outlive their render. Capture the current mirror
  // when a save is queued, preserving each gesture while requests serialize.
  latestBoardRef.current = currentBoard();

  /** Serialize saves; an earlier response cannot acknowledge a later edit. */
  const persistCurrentBoard = ({ refreshDerived = false }: { refreshDerived?: boolean } = {}): Promise<BoardDto> => {
    cancelAutosave();
    const previous = inFlightWriteRef.current;
    const board = latestBoardRef.current;
    const editSequence = editSequenceRef.current;
    const token = historyTokenRef.current;
    const request = (async () => {
      if (previous) await previous.catch(() => { /* An explicit save may retry a failed write. */ });
      const query = token ? `?history_token=${encodeURIComponent(token)}` : '';
      const response = await fetch(`/api/v1/projects/${projectId}/board` + query, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(board),
      });
      if (!response.ok) throw new Error(`${response.status} ${await response.text()}`);
      dirtyRef.current = editSequenceRef.current !== editSequence;
      rememberSavedParts(boardToPcbState(board).parts);
      if (refreshDerived) refreshDerivedBoardData();
      else setBoardRevision((version) => version + 1);
      return board;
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

  const finishBoardGesture = () => {
    if (!dirtyRef.current) return;
    void persistCurrentBoard({ refreshDerived: true }).catch((error) => {
      setStatus(`プロジェクトに保存できませんでした: ${(error as Error).message}`);
    });
  };

  useEffect(() => {
    if (!serverBoard || !hydrated) return;
    if (dirtyRef.current) {
      mergeServerBoard(serverBoard, 'Synced from server (in-flight parts kept)');
      return;
    }
    // The first sync says what was loaded. Later ones are mostly the echo of
    // this editor's own edit, whose result is already on the status line.
    applyServerBoard(serverBoard, announcedSyncRef.current ? null : boardStatus('Synced from server', serverBoard));
    announcedSyncRef.current = true;
    // Only a server board or hydration transition should adopt the external board.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [serverBoard, hydrated]);

  useEffect(() => {
    if (!hydrated || !dirtyRef.current) return;
    const timer = setTimeout(() => {
      autosaveTimerRef.current = null;
      if (!dirtyRef.current) return;
      void persistCurrentBoard({ refreshDerived: true }).catch((error) => {
        setStatus(`プロジェクトに保存できませんでした: ${(error as Error).message}`);
      });
    }, 600);
    autosaveTimerRef.current = timer;
    return () => {
      clearTimeout(timer);
      if (autosaveTimerRef.current === timer) autosaveTimerRef.current = null;
    };
    // A write occurs only after an edit; do not restart the debounce for status callbacks.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [parts, traces, drawings, vias, netSettings, zones, texts, hydrated, projectId]);

  const loadFromProjectBoard = () => {
    if (!serverBoard || serverBoardPartCount === 0) {
      setStatus('このプロジェクトにはまだ基板レイアウトがありません（API/MCP で作成してから Load してください）');
      return;
    }
    applyServerBoard(serverBoard, boardStatus('Loaded from project', serverBoard));
  };

  const saveToProjectBoard = async () => {
    setStatus('基板をプロジェクトに保存しています…');
    try {
      const board = await persistCurrentBoard();
      setStatus(`プロジェクトに保存しました: 部品 ${board.parts?.length ?? 0}、配線 ${board.traces?.length ?? 0}`);
    } catch (error) {
      setStatus(`プロジェクトに保存できませんでした: ${(error as Error).message}`);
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
    saveToProjectBoard,
    markBoardPersisted,
    boardRevision,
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
