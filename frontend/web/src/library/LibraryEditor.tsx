import { useLabel } from '../common/labels';
import { useText } from '../common/language';
import {
  createElement,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
  type SVGProps,
} from 'react';
import { LibraryBrowserModal, type BrowserCategory, type BrowserColumn } from '../common/LibraryBrowserModal';
import {
  footprintBrowserCategories,
  invalidateComponentIndex,
  invalidateFootprintIndex,
  loadComponentIndex,
  loadFootprintIndex,
  searchComponents,
  symbolBrowserCategories,
  symbolCatalogEntry,
  type FootprintEntry,
  type SymbolCatalogEntry,
} from '../common/libraryCatalog';
import { GridSettings } from '../common/GridSettings';
import { Modal } from '../common/Modal';
import { ToolRail, type ToolRailItem } from '../common/ToolRail';
import { useCanvasViewport, type Viewport } from '../common/useCanvasViewport';
import {
  libraryEditorConfig,
  DEFAULT_PAD,
  DEFAULT_PIN,
  DEFAULT_GRID,
  DEFAULT_SILK,
  GRID_PRESETS,
  type ToolSpec,
  incrementLabel,
  unitScale,
  type LibraryKind,
  type PadTemplate,
  type PinTemplate,
  type GridState,
  type SilkTemplate,
  type Tool,
} from './libraryEditorConfig';
import { PropertiesPanel } from './PropertiesPanel';
import { ToolOptions } from './ToolOptions';
import { FIT_ICON, TOOL_ICONS } from './toolIcons';
import { useLibraryDraft, type LibraryItem, type Pointer, type RenderNode } from './useLibraryDraft';

export type { LibraryKind } from './libraryEditorConfig';

// ── The "Open" dialog's rows ──────────────────────────────────────────

type BrowserRow = { id: string; title: string; detail: string; group: string };

function symbolRow(entry: SymbolCatalogEntry): BrowserRow {
  return { id: entry.key, title: entry.name, detail: entry.footprint ?? `ピン ${entry.pinCount}`, group: entry.library };
}

function footprintRow(entry: FootprintEntry): BrowserRow {
  return { id: entry.ref, title: entry.name, detail: entry.ref, group: entry.library };
}

function mapCategories<From>(categories: BrowserCategory<From>[], row: (from: From) => BrowserRow): BrowserCategory<BrowserRow>[] {
  return categories.map((c) => ({ ...c, groups: c.groups.map((g) => ({ ...g, rows: g.rows.map(row) })) }));
}

const BROWSER_COLUMNS: Record<LibraryKind, BrowserColumn<BrowserRow>[]> = {
  symbols: [
    { key: 'title', label: '名前', width: 260, minWidth: 140, cell: (row) => row.title, className: 'library-browser-cell-strong' },
    { key: 'id', label: 'ID', width: 260, minWidth: 140, cell: (row) => row.id, className: 'library-browser-cell-data' },
    { key: 'detail', label: 'フットプリント', width: 320, minWidth: 140, cell: (row) => row.detail, className: 'library-browser-cell-muted' },
  ],
  footprints: [
    { key: 'title', label: '名前', width: 420, minWidth: 160, cell: (row) => row.title, className: 'library-browser-cell-data' },
    { key: 'group', label: 'ライブラリ', width: 260, minWidth: 120, cell: (row) => row.group, className: 'library-browser-cell-muted' },
  ],
};

const browserRowText = (row: BrowserRow) => `${row.id} ${row.title} ${row.detail}`;

// ── Canvas helpers ────────────────────────────────────────────────────

function RenderNodes({ nodes, selected }: { nodes: RenderNode[]; selected: Set<string> }) {
  return <>{nodes.map((node, index) => {
    const attrs = {
      ...(node.attrs ?? {}),
      'data-kind': node.kind,
      'data-selected': node.id && selected.has(node.id) ? 'true' : undefined,
    } as SVGProps<SVGElement>;
    return createElement(node.tag ?? 'g', { key: node.id ?? `${node.kind}-${index}`, ...attrs }, node.text);
  })}</>;
}

/// Fit a world rectangle into an element of the given aspect, with a margin.
function fitView(box: [number, number, number, number], aspect: number): Viewport {
  const [x, y, w0, h0] = box;
  let w = Math.max(w0, 1e-3) * 1.15;
  let h = Math.max(h0, 1e-3) * 1.15;
  if (w / h > aspect) h = w / aspect; else w = h * aspect;
  return { x: x + w0 / 2 - w / 2, y: y + h0 / 2 - h / 2, width: w, height: h };
}

/// Placement settings survive switching between the two editors.
const templates = {
  pin: { ...DEFAULT_PIN } as PinTemplate,
  pad: { ...DEFAULT_PAD.smd } as PadTemplate,
  silk: { ...DEFAULT_SILK } as SilkTemplate,
};

type PendingAction = { label: string; run: () => void };

/// Grid choices are per library and remembered in this browser.
function loadGrid(kind: LibraryKind): GridState {
  try {
    const raw = localStorage.getItem(`air-eda:libed-grid:${kind}`);
    if (raw) {
      const parsed = JSON.parse(raw) as Partial<GridState>;
      return {
        visible: typeof parsed.visible === 'boolean' ? parsed.visible : DEFAULT_GRID[kind].visible,
        pitch: typeof parsed.pitch === 'number' && parsed.pitch > 0 ? parsed.pitch : DEFAULT_GRID[kind].pitch,
        snap: typeof parsed.snap === 'boolean' ? parsed.snap : DEFAULT_GRID[kind].snap,
      };
    }
  } catch { /* storage unavailable: use the defaults */ }
  return DEFAULT_GRID[kind];
}

function storeGrid(kind: LibraryKind, grid: GridState) {
  try { localStorage.setItem(`air-eda:libed-grid:${kind}`, JSON.stringify(grid)); } catch { /* not remembered */ }
}

export function LibraryEditor({ projectId, kind }: { projectId: string; kind: LibraryKind }) {
  const labelText = useLabel();
  const uiText = useText();
  const { copy, tools } = useMemo(() => libraryEditorConfig(kind, uiText), [kind, uiText]);
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}/editor-libraries/${kind}`;
  const isFootprint = kind === 'footprints';
  const scale = unitScale(kind);

  const [status, setStatus] = useState<{ text: string; tone: 'info' | 'ok' | 'error' }>({ text: '', tone: 'info' });
  const say = useCallback((text: string, tone: 'info' | 'ok' | 'error' = 'info') => setStatus({ text, tone }), []);
  const [tool, setToolState] = useState<Tool>('select');
  const [pin, setPinState] = useState<PinTemplate>(templates.pin);
  const [pad, setPadState] = useState<PadTemplate>(templates.pad);
  const [silk, setSilkState] = useState<SilkTemplate>(templates.silk);
  const [dialog, setDialog] = useState<'open' | 'create' | null>(null);
  const [pendingAction, setPendingAction] = useState<PendingAction | null>(null);
  const [newId, setNewId] = useState('');
  const [newName, setNewName] = useState('');
  const [catalog, setCatalog] = useState<{ categories: BrowserCategory<BrowserRow>[]; all: BrowserRow[]; error: string | null; loading: boolean }>(
    { categories: [], all: [], error: null, loading: false },
  );

  const [gridState, setGridState] = useState<GridState>(() => loadGrid(kind));
  useEffect(() => setGridState(loadGrid(kind)), [kind]);
  const setGrid = (next: Partial<GridState>) => {
    const merged = { ...gridState, ...next };
    storeGrid(kind, merged);
    setGridState(merged);
  };
  const gridRef = useRef(gridState);
  gridRef.current = gridState;
  const setPin = (next: PinTemplate) => { templates.pin = next; setPinState(next); };
  const setPad = (next: PadTemplate) => { templates.pad = next; setPadState(next); };
  const setSilk = (next: SilkTemplate) => { templates.silk = next; setSilkState(next); };

  // ── View ───────────────────────────────────────────────────────────
  const canvasRef = useRef<SVGSVGElement | null>(null);
  const { viewport, setViewport, onWheel, beginPan, updatePan, endPan, fitRef } = useCanvasViewport({
    baseWidth: 100,
    baseHeight: 100,
    minZoom: 0.01,
    maxZoom: 400,
    zoomNeedsShift: false,
    fitElementAspect: true,
  });
  const viewportRef = useRef(viewport);
  viewportRef.current = viewport;
  const attachCanvas = useCallback((element: SVGSVGElement | null) => {
    canvasRef.current = element;
    fitRef(element);
  }, [fitRef]);
  const view = useCallback(() => {
    const element = canvasRef.current;
    if (!element) return null;
    const v = viewportRef.current;
    return {
      rect: element.getBoundingClientRect(),
      viewBox: [v.x, v.y, v.width, v.height] as [number, number, number, number],
      grid: gridRef.current.pitch,
      snap: gridRef.current.snap,
    };
  }, []);

  const doc = useLibraryDraft(base, say, view);
  const { draft, shown, selection, run } = doc;

  const fit = useCallback(() => {
    const element = canvasRef.current;
    const box = shown?.render?.view_box;
    if (!element || !box) return;
    const rect = element.getBoundingClientRect();
    if (rect.width > 0 && rect.height > 0) setViewport(fitView(box, rect.width / rect.height));
  }, [setViewport, shown]);

  // Fit once when a different item is opened (or restored after switching pages).
  const fittedId = useRef<string | null>(null);
  useEffect(() => {
    if (!draft || fittedId.current === draft.id) return;
    fittedId.current = draft.id;
    requestAnimationFrame(() => fit());
  }, [draft, fit]);

  // ── Drawing state ──────────────────────────────────────────────────
  const dragStartRef = useRef<Pointer | null>(null);
  /// A rectangle or circle in progress: the first click fixed one corner (or
  /// the centre), the shape follows the pointer, and the next click fixes the
  /// other corner (or the radius). `pressed` is true during the press that
  /// started it, so a drag released elsewhere also finishes the shape.
  const shapeRef = useRef<{ start: Pointer; pressed: boolean } | null>(null);
  /// The line or polygon being drawn, one click at a time. Its id is a
  /// promise: it is set on the first click, before the server has answered,
  /// so quick clicks extend this drawing instead of each starting a new one.
  const drawingRef = useRef<{ id: Promise<string | null>; closed: boolean } | null>(null);
  /// Insert waits for the previous Insert, so each repeat steps from the last.
  const repeatChain = useRef<Promise<unknown>>(Promise.resolve());
  /// The last two pins or pads placed, for Insert (repeat with the same step).
  const placedRef = useRef<string[]>([]);

  const finishDrawing = useCallback(() => {
    const drawing = drawingRef.current;
    if (!drawing) return;
    drawingRef.current = null;
    void drawing.id.then((id) => {
      if (id) void run('finish', 'commit', { ids: [id], patch: { closed: drawing.closed }, history: 'none' });
    });
  }, [run]);

  const cancelDrawing = useCallback(() => {
    const drawing = drawingRef.current;
    if (!drawing) return;
    drawingRef.current = null;
    doc.clearPreview();
    // The drawing is one undo step (its first click); take it back once every
    // click already sent has landed.
    void drawing.id.then(() => doc.settled()).then(() => {
      doc.undo();
      say('描画を取り消しました');
    });
  }, [doc, say]);

  const cancelShape = useCallback(() => {
    if (!shapeRef.current) return false;
    shapeRef.current = null;
    doc.clearPreview();
    return true;
  }, [doc]);

  const chooseTool = useCallback((next: Tool) => {
    finishDrawing();
    cancelShape();
    setToolState(next);
  }, [cancelShape, finishDrawing]);

  // ── Guarding unsaved changes ───────────────────────────────────────
  function guarded(label: string, action: () => void) {
    if (doc.dirty) setPendingAction({ label, run: action });
    else action();
  }

  async function openItem(id: string) {
    setDialog(null);
    fittedId.current = null;
    placedRef.current = [];
    drawingRef.current = null;
    await doc.open(id);
    chooseTool('select');
  }

  async function createItem() {
    const id = newId.trim();
    if (!id) return;
    fittedId.current = null;
    placedRef.current = [];
    const created = await doc.create(id, newName.trim());
    if (!created) return;
    // The new item belongs in the "Open" tree from now on.
    if (isFootprint) invalidateFootprintIndex(); else invalidateComponentIndex();
    setCatalog((c) => ({ ...c, all: [] }));
    setDialog(null);
    setNewId('');
    setNewName('');
    chooseTool('select');
  }

  // ── The "Open" dialog's tree ──────────────────────────────────────
  const loadCatalog = useCallback(async () => {
    setCatalog((c) => ({ ...c, loading: c.all.length === 0, error: null }));
    try {
      if (kind === 'symbols') {
        const categories = mapCategories(symbolBrowserCategories(await loadComponentIndex()), symbolRow);
        setCatalog({ categories, all: categories.flatMap((c) => c.groups.flatMap((g) => g.rows)), error: null, loading: false });
      } else {
        const index = await loadFootprintIndex();
        setCatalog({ categories: mapCategories(footprintBrowserCategories(index), footprintRow), all: index.map(footprintRow), error: null, loading: false });
      }
    } catch (error) {
      setCatalog((c) => ({ ...c, loading: false, error: (error as Error).message }));
    }
  }, [kind]);

  const { all: allRows } = catalog;
  const searchLibrary = useCallback(async (query: string, limit: number): Promise<BrowserRow[]> => {
    if (kind === 'symbols') return (await searchComponents(query, limit)).map((e) => symbolRow(symbolCatalogEntry(e)));
    const q = query.toLowerCase();
    const hits: BrowserRow[] = [];
    for (const row of allRows) {
      if (row.id.toLowerCase().includes(q)) hits.push(row);
      if (hits.length >= limit) break;
    }
    return hits;
  }, [allRows, kind]);

  function showDialog(which: 'open' | 'create') {
    finishDrawing();
    setDialog(which);
    if (which === 'open') void loadCatalog();
  }

  useEffect(() => {
    setDialog(null);
    setPendingAction(null);
    setCatalog({ categories: [], all: [], error: null, loading: false });
    setToolState('select');
    fittedId.current = null;
    say('');
  }, [kind, say]);

  // ── What a tool puts down ─────────────────────────────────────────
  const silkItem = (kindName: string) => (isFootprint ? { kind: kindName, stroke_width: silk.width * scale, side: silk.side } : { kind: kindName });
  const pinItem = () => ({ kind: 'pin', angle: pin.angle, length: pin.length, type: pin.type, name: pin.name });
  const padItem = () => ({
    kind: 'pad',
    shape: pad.shape,
    width: pad.width * scale,
    height: pad.height * scale,
    plated_through: pad.mount === 'tht',
    hole_diameter: pad.mount === 'tht' ? pad.drill * scale : 0,
  });
  const polyItem = () => (isFootprint ? { kind: 'polyline', width: silk.width * scale, side: silk.side } : { kind: 'polyline' });

  /// Placing goes through the same queue as Insert, so an Insert pressed right
  /// after a click repeats that pin rather than finding nothing placed yet.
  function place(item: Record<string, unknown>, pointer: Pointer, start: Pointer) {
    repeatChain.current = repeatChain.current.then(async () => {
      const answer = await run('add', 'commit', { pointer, start, item });
      const id = answer?.selection[0];
      if (id) placedRef.current = [placedRef.current[placedRef.current.length - 1], id].filter(Boolean) as string[];
    });
  }

  /// KiCad's Insert: the last pin or pad again, one step on, number and name
  /// incremented. The step is the one between the last two placed, or 2.54 mm
  /// down.
  function repeatLast() {
    repeatChain.current = repeatChain.current.then(repeatOnce);
  }

  async function repeatOnce() {
    const items = doc.latest()?.items ?? [];
    const [previousId, lastId] = placedRef.current.length === 2 ? placedRef.current : [undefined, placedRef.current[0]];
    const last = items.find((i) => i.id === lastId);
    if (!last) { say('繰り返す項目がありません。先にピン／パッドを置いてください'); return; }
    const previous = items.find((i) => i.id === previousId);
    const anchor = (item: LibraryItem): [number, number] => (item.kind === 'pad'
      ? [Number(item.x) + Number(item.width) / 2, Number(item.y) + Number(item.height) / 2]
      : [Number(item.x), Number(item.y)]);
    const [lx, ly] = anchor(last);
    const [dx, dy] = previous && previous.kind === last.kind
      ? [lx - anchor(previous)[0], ly - anchor(previous)[1]]
      : [0, 2.54 * scale];
    const item = last.kind === 'pin'
      ? { kind: 'pin', angle: last.angle, length: last.length, type: last.type, name: incrementLabel(String(last.name ?? '')), at: [lx + dx, ly + dy] }
      : { kind: 'pad', shape: last.shape, width: last.width, height: last.height, plated_through: last.plated_through, hole_diameter: last.hole_diameter ?? 0, at: [lx + dx, ly + dy] };
    const answer = await run('add', 'commit', { item });
    const id = answer?.selection[0];
    if (id) placedRef.current = [lastId!, id];
  }

  function rotate() {
    if (tool === 'pin') {
      // KiCad's R while placing: a quarter turn anticlockwise.
      setPin({ ...pin, angle: (pin.angle + 270) % 360 });
      return;
    }
    if (tool === 'pad') {
      setPad({ ...pad, width: pad.height, height: pad.width });
      return;
    }
    if (selection.length) void run('rotate', 'commit', { selected: true });
  }

  // ── Pointer ───────────────────────────────────────────────────────
  const at = (event: ReactPointerEvent<SVGSVGElement>): Pointer => ({ client_x: event.clientX, client_y: event.clientY });

  async function onPointerDown(event: ReactPointerEvent<SVGSVGElement>) {
    if (beginPan(event)) return;
    if (!draft || doc.busy || event.button !== 0) return;
    event.currentTarget.focus();
    const pointer = at(event);
    if (tool === 'delete') {
      void run('delete', 'commit', { pointer });
      return;
    }
    if (tool === 'line' || tool === 'polygon') {
      const drawing = drawingRef.current;
      if (drawing) {
        const id = await drawing.id;
        if (id) void run('extend', 'commit', { ids: [id], pointer, history: 'none' });
        return;
      }
      const id = run('add', 'commit', { pointer, start: pointer, item: polyItem() }).then((answer) => answer?.selection[0] ?? null);
      drawingRef.current = { id, closed: tool === 'polygon' };
      return;
    }
    if (tool === 'rect' || tool === 'circle') {
      const shape = shapeRef.current;
      if (shape) {
        // The second click: the opposite corner, or the radius.
        shapeRef.current = null;
        void run('add', 'commit', { pointer, start: shape.start, item: silkItem(tool) });
        return;
      }
      shapeRef.current = { start: pointer, pressed: true };
      event.currentTarget.setPointerCapture(event.pointerId);
      return;
    }
    event.currentTarget.setPointerCapture(event.pointerId);
    dragStartRef.current = pointer;
    if (tool === 'move') void run('move', 'preview', { pointer, start: pointer });
    else if (tool === 'pin') void run('add', 'preview', { pointer, start: pointer, item: pinItem() });
    else if (tool === 'pad') void run('add', 'preview', { pointer, start: pointer, item: padItem() });
  }

  function onPointerMove(event: ReactPointerEvent<SVGSVGElement>) {
    if (updatePan(event)) return;
    const pointer = at(event);
    const drawing = drawingRef.current;
    if (drawing) {
      void drawing.id.then((id) => {
        if (id && drawingRef.current === drawing) void run('track', 'preview', { ids: [id], pointer });
      });
      return;
    }
    const shape = shapeRef.current;
    if (shape && (tool === 'rect' || tool === 'circle')) {
      void run('add', 'preview', { pointer, start: shape.start, item: silkItem(tool) });
      return;
    }
    const start = dragStartRef.current;
    if (!start || !event.currentTarget.hasPointerCapture(event.pointerId)) return;
    if (tool === 'move') void run('move', 'preview', { pointer, start });
    else if (tool === 'pad') void run('add', 'preview', { pointer, start, item: padItem() });
  }

  function onPointerUp(event: ReactPointerEvent<SVGSVGElement>) {
    if (endPan()) return;
    const shape = shapeRef.current;
    if (shape?.pressed) {
      if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
      shape.pressed = false;
      // Released far from where it was pressed: that was a drag, and it ends
      // the shape. Released in place: wait for the second click.
      const moved = Math.hypot(event.clientX - shape.start.client_x, event.clientY - shape.start.client_y) > 4;
      if (moved && (tool === 'rect' || tool === 'circle')) {
        shapeRef.current = null;
        void run('add', 'commit', { pointer: at(event), start: shape.start, item: silkItem(tool) });
      }
      return;
    }
    const start = dragStartRef.current;
    dragStartRef.current = null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId);
    if (!start || !draft) return;
    const pointer = at(event);
    if (tool === 'move') void run('move', 'commit', { pointer, start });
    else if (tool === 'pin') void place(pinItem(), pointer, start);
    else if (tool === 'pad') void place(padItem(), pointer, start);
    else if (tool === 'select') void run('set', 'commit', { pointer, start, patch: { interaction: 'select' } });
  }

  // ── Keyboard ──────────────────────────────────────────────────────
  function onKeyDown(event: KeyboardEvent) {
    if (dialog || pendingAction) return;
    const target = event.target as HTMLElement;
    const typing = ['INPUT', 'SELECT', 'TEXTAREA'].includes(target.tagName);
    const key = event.key.toLowerCase();
    const mod = event.metaKey || event.ctrlKey;
    if (mod && key === 's') { event.preventDefault(); if (draft && doc.dirty) void doc.save(); return; }
    if (typing) return;
    if (mod && key === 'z') { event.preventDefault(); if (event.shiftKey) doc.redo(); else doc.undo(); return; }
    if (mod && key === 'y') { event.preventDefault(); doc.redo(); return; }
    if (mod || event.altKey) return;
    if (key === 'escape') {
      if (drawingRef.current) cancelDrawing();
      else if (!cancelShape()) { dragStartRef.current = null; chooseTool('select'); }
      return;
    }
    if (key === 'enter' && drawingRef.current) { event.preventDefault(); finishDrawing(); return; }
    if (key === 'o') { event.preventDefault(); guarded('別の項目を開く', () => showDialog('open')); return; }
    if (key === 'n') { event.preventDefault(); guarded(uiText('新規作成', 'Create new'), () => showDialog('create')); return; }
    if (!draft) return;
    if (key === 'delete' || key === 'backspace') { event.preventDefault(); void run('delete', 'commit', { selected: true }); return; }
    if (key === 'f') { event.preventDefault(); fit(); return; }
    if (key === 'r') { event.preventDefault(); rotate(); return; }
    if (key === 'insert') { event.preventDefault(); repeatLast(); return; }
    const choice = tools.find((t) => t.key.toLowerCase() === key);
    if (choice) { event.preventDefault(); chooseTool(choice.id); }
  }
  const keyHandlerRef = useRef(onKeyDown);
  keyHandlerRef.current = onKeyDown;
  useEffect(() => {
    const listener = (event: KeyboardEvent) => keyHandlerRef.current(event);
    window.addEventListener('keydown', listener);
    return () => window.removeEventListener('keydown', listener);
  }, []);

  // ── Derived view state ────────────────────────────────────────────
  const nodes = shown?.render?.items ?? [];
  const selectedSet = useMemo(() => new Set(selection), [selection]);
  const selectedItem = draft?.items?.find((item) => item.id === selection[0]) ?? null;
  const pinCount = draft?.items?.filter((i) => i.kind === 'pin').length ?? 0;
  const padCount = draft?.items?.filter((i) => i.kind === 'pad').length ?? 0;
  const activeTool = tools.find((t) => t.id === tool);

  const [pxPerUnit, setPxPerUnit] = useState(1);
  useEffect(() => {
    const element = canvasRef.current;
    if (element) setPxPerUnit(element.getBoundingClientRect().width / viewport.width);
  }, [viewport]);
  // Drawn at the chosen pitch, coarsened until the dots are 8 px apart.
  const grid = gridState.pitch;
  let gridStep = grid;
  while (gridStep * pxPerUnit < 8) gridStep *= 5;
  const dot = 1.1 / Math.max(pxPerUnit, 1e-6);

  // The rail: select / move, then placing (pin or pad), then drawing, then
  // delete, then view.
  const railItem = (choice: ToolSpec): ToolRailItem => ({
    id: choice.id,
    label: `${choice.label} — ${choice.hint}`,
    shortcut: choice.key,
    icon: TOOL_ICONS[choice.id],
    active: tool === choice.id,
    onSelect: () => chooseTool(choice.id),
  });
  const railGroups: ToolRailItem[][] = [
    tools.filter((t) => t.group === 'edit' && t.id !== 'delete').map(railItem),
    tools.filter((t) => t.group === 'place').map(railItem),
    tools.filter((t) => t.group === 'draw').map(railItem),
    tools.filter((t) => t.id === 'delete').map(railItem),
    [{ id: 'fit', label: uiText('全体を表示', 'Fit to view'), shortcut: 'F', icon: FIT_ICON, onSelect: fit }],
  ];

  return (
    <section className={`libed${draft ? '' : ' libed-nodoc'}`} aria-label={uiText(`${copy.title}エディタ`, `${copy.title} editor`)}>
      <header className="libed-bar">
        <div className="libed-bar-actions">
          <button type="button" className="libed-bar-button" onClick={() => guarded('別の項目を開く', () => showDialog('open'))} title={uiText(`${copy.noun}を開く（O）`, `Open ${copy.noun} (O)`)}>
            {uiText(`${copy.noun}を開く`, `Open ${copy.noun}`)}<kbd>O</kbd>
          </button>
          <button type="button" className="libed-bar-button" onClick={() => guarded(uiText('新規作成', 'Create new'), () => showDialog('create'))} title={uiText(`新しい${copy.noun}（N）`, `New ${copy.noun} (N)`)}>
            {uiText('＋ 新規', '＋ New')}<kbd>N</kbd>
          </button>
        </div>
        {draft ? (
          <div className="libed-title">
            <h3>{draft.name}</h3>
            <span className="libed-title-meta">{draft.id} · r{doc.saved?.revision ?? 0} · {isFootprint ? `パッド ${padCount}` : `ピン ${pinCount}`}</span>
          </div>
        ) : <span className="libed-title-placeholder">{uiText(`${copy.title}エディタ`, `${copy.title} editor`)}</span>}
        {draft ? (
          <div className="libed-bar-save">
            <span className={`libed-save-state${doc.dirty ? ' libed-save-state-dirty' : ''}`} role="status">
              {doc.dirty ? uiText('未保存の変更があります', 'Unsaved changes') : uiText('保存済み', 'Saved')}
            </span>
            <button type="button" className="libed-bar-button" onClick={doc.undo} disabled={!doc.canUndo} title={uiText('取り消し（Ctrl+Z）', 'Undo (Ctrl+Z)')}>{uiText('取り消し', 'Undo')}</button>
            <button type="button" className="libed-bar-button" onClick={doc.redo} disabled={!doc.canRedo} title={uiText('やり直し（Ctrl+Shift+Z）', 'Redo (Ctrl+Shift+Z)')}>{uiText('やり直し', 'Redo')}</button>
            <button type="button" className="libed-primary" onClick={() => void doc.save()} disabled={!doc.dirty || doc.busy} title={uiText('ライブラリへ保存（Ctrl+S）', 'Save to library (Ctrl+S)')}>
              {uiText('保存', 'Save')}<kbd>⌘S</kbd>
            </button>
          </div>
        ) : null}
      </header>

      <div className="libed-main">
        <div className="libed-canvas-wrap">
          {draft ? (
            <>
              <ToolRail label={uiText(`${copy.title}のツール`, `${copy.title} tools`)} groups={railGroups} />
              <div className="libed-options-card">
                <ToolOptions tool={tool} isFootprint={isFootprint} pin={pin} pad={pad} silk={silk} onPin={setPin} onPad={setPad} onSilk={setSilk} />
              </div>
            </>
          ) : null}
          {draft ? (
            <svg
              ref={attachCanvas}
              className={`libed-canvas libed-canvas-${tool} libed-canvas-${kind}`}
              viewBox={`${viewport.x} ${viewport.y} ${viewport.width} ${viewport.height}`}
              preserveAspectRatio="xMidYMid meet"
              role="application"
              aria-label={uiText(`${copy.title}キャンバス。${activeTool?.hint ?? ''}`, `${copy.title} canvas. ${activeTool?.hint ?? ''}`)}
              tabIndex={0}
              onPointerDown={(e) => void onPointerDown(e)}
              onPointerMove={onPointerMove}
              onPointerUp={onPointerUp}
              onPointerCancel={() => { dragStartRef.current = null; cancelShape(); endPan(); }}
              onDoubleClick={finishDrawing}
              onWheel={onWheel}
              onContextMenu={(e) => { e.preventDefault(); finishDrawing(); }}
            >
              <defs>
                <pattern id={`libed-grid-${kind}`} width={gridStep} height={gridStep} patternUnits="userSpaceOnUse">
                  <circle cx={0} cy={0} r={dot} className="libed-grid-dot" />
                </pattern>
              </defs>
              {gridState.visible ? (
                <rect x={viewport.x} y={viewport.y} width={viewport.width} height={viewport.height} fill={`url(#libed-grid-${kind})`} pointerEvents="none" />
              ) : null}
              <g className="libed-origin" pointerEvents="none">
                <line x1={-grid} y1={0} x2={grid} y2={0} />
                <line x1={0} y1={-grid} x2={0} y2={grid} />
              </g>
              <RenderNodes nodes={nodes} selected={selectedSet} />
            </svg>
          ) : (
            <div className="libed-empty">
              <p>{uiText(`編集する${copy.noun}を開くか、新しく作成します。`, `Open a ${copy.noun} to edit or create a new one.`)}</p>
              <div className="libed-empty-actions">
                <button type="button" className="libed-primary" onClick={() => showDialog('open')}>{uiText(`${copy.noun}を開く`, `Open ${copy.noun}`)}</button>
                <button type="button" className="libed-bar-button" onClick={() => showDialog('create')}>{uiText('＋ 新規作成', '＋ Create new')}</button>
              </div>
            </div>
          )}
          {draft ? (
            <p className={`libed-status libed-status-${status.tone}`} role="status" aria-live="polite">
              {status.text || `${activeTool?.hint ?? ''}　ホイールで拡大縮小、中ボタンのドラッグで移動`}
            </p>
          ) : null}
        </div>
      </div>

      {draft ? (
        <PropertiesPanel
          kind={kind}
          item={selectedItem}
          selectedCount={selection.length}
          issues={draft.validation ?? []}
          onField={(field, value) => selectedItem && void run('set', 'commit', { ids: [selectedItem.id], patch: { [field]: value } })}
          onDelete={() => void run('delete', 'commit', { selected: true })}
          onRotate={() => void run('rotate', 'commit', { selected: true })}
          onSelect={(id) => doc.setSelection([id])}
          onError={(message) => say(message, 'error')}
        >
          <section className="libed-props-section">
            <h4>{uiText('グリッド', 'Grid')}</h4>
            <GridSettings
              idPrefix={`libed-${kind}`}
              visible={gridState.visible}
              onVisibleChange={(visible) => setGrid({ visible })}
              snap={gridState.snap}
              onSnapChange={(snap) => setGrid({ snap })}
              value={gridState.pitch}
              onValueChange={(pitch) => setGrid({ pitch })}
              presets={GRID_PRESETS[kind]}
            />
          </section>
        </PropertiesPanel>
      ) : null}

      <LibraryBrowserModal
        open={dialog === 'open'}
        title={uiText(`${copy.noun}を開く`, `Open ${copy.noun}`)}
        noun={copy.noun}
        categories={catalog.categories}
        loading={catalog.loading}
        loadError={catalog.error}
        columns={BROWSER_COLUMNS[kind]}
        rowKey={(row) => row.id}
        rowText={browserRowText}
        search={searchLibrary}
        searchPlaceholder={kind === 'symbols' ? uiText('全シンボルを検索（例: RP2040 / LDO / 74HC）', 'Search symbols (e.g. RP2040, LDO, 74HC)') : uiText('全フットプリントを検索（例: QFN-56 / 0603 / PinHeader_1x04）', 'Search footprints (e.g. QFN-56, 0603, PinHeader_1x04)')}
        currentKey={draft?.id ?? null}
        headerActions={<button type="button" className="libed-bar-button" onClick={() => setDialog('create')}>{uiText('＋ 新規作成', '＋ Create new')}</button>}
        onPick={(row) => void openItem(row.id)}
        onClose={() => setDialog(null)}
      />

      {dialog === 'create' ? (
        <Modal title={uiText(`新しい${copy.noun}`, `New ${copy.noun}`)} onClose={() => setDialog(null)} className="libed-create-panel">
          <form className="overlay-content libed-create" onSubmit={(e) => { e.preventDefault(); void createItem(); }}>
            <div className="libed-create-field">
              <label htmlFor="libed-new-id">ID</label>
              <input id="libed-new-id" value={newId} onChange={(e) => setNewId(e.target.value)} placeholder={copy.idPlaceholder} spellCheck={false} autoFocus aria-describedby="libed-new-id-hint" />
              <small id="libed-new-id-hint">{copy.idHint}{uiText('。作成後は変更できません。', '. The ID is fixed after creation.')}</small>
            </div>
            <div className="libed-create-field">
              <label htmlFor="libed-new-name">{uiText('名前', 'Name')}</label>
              <input id="libed-new-name" value={newName} onChange={(e) => setNewName(e.target.value)} placeholder={uiText('省略時は ID', 'Defaults to the ID')} />
            </div>
            <p className="libed-create-note">{uiText('共有ライブラリに投稿され、他のユーザーも検索・利用できます。更新できるのは作成者と管理者です。', 'Other users can find and use items in the shared library. Only the creator and administrators can update them.')}</p>
            <p className="libed-create-note">
              {kind === 'symbols' ? uiText('1 本のピンと本体の矩形が入った状態でライブラリに作られます。', 'The new symbol starts with one pin and a rectangular body.') : uiText('1 つのパッドが入った状態でライブラリに作られます。', 'The new footprint starts with one pad.')}
              {uiText('以降の編集は「保存」するまでライブラリに書かれません。', 'Choose Save to write subsequent changes to the library.')}
            </p>
            <div className="libed-create-actions">
              <button type="button" className="libed-bar-button" onClick={() => setDialog(null)}>{uiText('キャンセル', 'Cancel')}</button>
              <button type="submit" className="libed-primary" disabled={doc.busy || !newId.trim()}>{uiText('作成して開く', 'Create and open')}</button>
            </div>
          </form>
        </Modal>
      ) : null}

      {pendingAction ? (
        <Modal title={uiText('未保存の変更があります', 'Unsaved changes')} onClose={() => setPendingAction(null)} className="libed-create-panel">
          <div className="overlay-content libed-create">
            <p className="libed-create-note">{uiText(`「${draft?.name}」の変更はまだライブラリに保存されていません。${pendingAction.label}前にどうしますか？`, `Save changes to “${draft?.name}” in the library before continuing?`)}</p>
            <div className="libed-create-actions">
              <button type="button" className="libed-bar-button" onClick={() => setPendingAction(null)}>{uiText('キャンセル', 'Cancel')}</button>
              <button
                type="button"
                className="libed-bar-button libed-danger"
                onClick={async () => { const action = pendingAction; setPendingAction(null); await doc.revert(); action.run(); }}
              >
                {labelText('continueWithoutSaving')}
              </button>
              <button
                type="button"
                className="libed-primary"
                onClick={async () => { const action = pendingAction; setPendingAction(null); if (await doc.save()) action.run(); }}
              >
                {labelText('saveAndContinue')}
              </button>
            </div>
          </div>
        </Modal>
      ) : null}
    </section>
  );
}
