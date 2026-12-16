import type { LocalizedMessage } from '../common/language';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { loadComponentIndex, onComponentIndexInvalidated, searchComponents, normalizeSymbolCategory, type SymbolIndexEntry } from '../common/libraryCatalog';
import { librarySymbolGraphic } from './librarySymbol';
import { parseSymbolRef, type SymbolGraphic } from './symbolGraphics';
import type { LibraryPart, SchematicProjectDto } from './types';

type Params = {
  browsing: boolean;
  sheetVisible?: boolean;
  projectId: string;
  project: SchematicProjectDto | null;
  setStatus: (status: LocalizedMessage) => void;
};

/** Extract the component ID (slug) from a symbol_ref. Preserves library prefixes and removes only the unit suffix. */
export function componentIdFromSymbolRef(symbolRef: string | null | undefined): string | null {
  const trimmed = symbolRef?.trim();
  if (!trimmed) return null;
  // Only the unit suffix comes off. The rest is the component id verbatim —
  // the same thing `project_symbol_graphics` looks up on the backend, and the
  // key `resolveComponentGraphic` reads the cache by. Stripping a "Library:"
  // prefix here (as this used to) filed a legacy symbol under a key nobody
  // asked for, so every lookup missed.
  const base = trimmed.split('#')[0];
  return base || null;
}


function buildSymbolLibraryItems(parts: LibraryPart[]): Array<{ symbol_ref: string; mapped_footprint_ref: string | null; count: number }> {
  const grouped = new Map<string, { count: number; footprintVotes: Map<string, number> }>();

  for (const part of parts) {
    const symbol = part.symbol_ref?.trim().toUpperCase();
    if (!symbol) {
      continue;
    }

    const bucket = grouped.get(symbol) ?? { count: 0, footprintVotes: new Map<string, number>() };
    bucket.count += 1;
    if (part.footprint_ref?.trim()) {
      const key = part.footprint_ref.trim();
      bucket.footprintVotes.set(key, (bucket.footprintVotes.get(key) ?? 0) + 1);
    }
    grouped.set(symbol, bucket);
  }

  return Array.from(grouped.entries())
    .map(([symbol_ref, bucket]) => {
      const mapped_footprint_ref = Array.from(bucket.footprintVotes.entries())
        .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))[0]?.[0] ?? null;
      return {
        symbol_ref,
        mapped_footprint_ref,
        count: bucket.count,
      };
    })
    .sort((a, b) => b.count - a.count || a.symbol_ref.localeCompare(b.symbol_ref));
}

/** Owns catalog searches and the lazy symbol-geometry cache. */
export function useSchematicLibrary({ projectId, project, setStatus, browsing, sheetVisible = true }: Params) {
  const [libraryParts, setLibraryParts] = useState<LibraryPart[]>([]);
  const [symbolGraphics, setSymbolGraphics] = useState<Record<string, SymbolGraphic>>({});
  const [symbolGraphicsVersion, setSymbolGraphicsVersion] = useState(0);
  const [globalIndex, setSymbolIndex] = useState<SymbolIndexEntry[]>([]);
  const adopted = useMemo<SymbolIndexEntry[]>(() => Object.entries(project?.library?.components || {})
    .filter(([, record]) => record.shared_library)
    .map(([key, r]) => ({key, name:r.name || key, library:r.shared_library!.publisher,
      reference:r.symbol?.designator_prefix || 'U', footprint:r.footprint?.name || null,
      pin_count:r.symbol?.pins?.length || 0, category:normalizeSymbolCategory(r.category)})), [project?.library]);
  const symbolIndex = useMemo(() => [...adopted, ...globalIndex.filter(e => !adopted.some(a => a.key === e.key))], [adopted, globalIndex]);
  const [indexState, setIndexState] = useState<'loading' | 'ready' | 'error'>('loading');
  const indexRequest = useRef(0);
  // Picking a symbol starts a fetch for its cursor preview. Dropping it must await
  // that same result, even before React has rendered the newly loaded graphics.
  const symbolRequests = useRef(new Map<string, Promise<SymbolGraphic | null>>());
  const [loadingLibrary, setLoadingLibrary] = useState(false);
  const [kicadFootprintHints, setKicadFootprintHints] = useState<string[]>([]);
  const symbolLibraryItems = useMemo(() => buildSymbolLibraryItems(libraryParts), [libraryParts]);
  const availableFootprints = useMemo(() => {
    const refs = new Set<string>();
    for (const part of libraryParts) {
      const ref = part.footprint_ref?.trim();
      if (ref) {
        refs.add(ref);
      }
    }
    for (const fp of kicadFootprintHints) {
      refs.add(fp);
    }
    return Array.from(refs).sort((a, b) => a.localeCompare(b));
  }, [libraryParts, kicadFootprintHints]);
  const availableSymbols = useMemo(() => {
    // Base catalog comes from the lightweight index so the full symbol list is
    // available for autocomplete without loading every symbol's geometry.
    const keys = new Set<string>();
    for (const entry of symbolIndex) {
      keys.add(entry.key);
    }
    // Expand multi-unit symbols for libraries whose graphics are already loaded.
    for (const [key, graphic] of Object.entries(symbolGraphics)) {
      if (graphic.units && graphic.units.length > 1) {
        keys.delete(key);
        for (const unit of graphic.units) {
          keys.add(`${key}#${unit.unit}`);
        }
      } else {
        keys.add(key);
      }
    }
    return Array.from(keys).sort((a, b) => a.localeCompare(b));
  }, [symbolIndex, symbolGraphics]);


  function mergeLibraryParts(...batches: LibraryPart[][]): LibraryPart[] {
    const merged = new Map<string, LibraryPart>();
    for (const batch of batches) {
      for (const part of batch) {
        merged.set(part.id, part);
      }
    }
    return Array.from(merged.values());
  }

  useEffect(() => {
    setLibraryParts((previous) => mergeLibraryParts(previous));
  }, []);

  // Symbol index is loaded lazily — only when the user opens the Add Parts
  // dialog or searches symbols.  Don't fetch it eagerly on mount.

  // On schematic load, fetch symbol graphics ONLY for the components this
  // schematic actually references, using their component IDs.
  // Track which component IDs we've already queued for loading,
  // so project state updates (e.g. moving a component) don't re-fetch.
  const loadedSymbolIdsRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    if (!sheetVisible || !project) return;
    const ids = new Set<string>();
    for (const component of project.schematic.components ?? []) {
      const id = componentIdFromSymbolRef(component.symbol_ref);
      if (id) ids.add(id);
    }
    // Only fetch IDs we haven't already loaded
    const newIds = Array.from(ids).filter((id) => !loadedSymbolIdsRef.current.has(id));
    if (newIds.length > 0) {
      for (const id of newIds) loadedSymbolIdsRef.current.add(id);
      void loadSymbolGraphics(newIds);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sheetVisible, project?.schematic.components]);

  async function loadSymbolGraphics(ids: string[]): Promise<Record<string, SymbolGraphic>> {
    const requests = symbolRequests.current;
    const uniqueIds = [...new Set(ids.map(id => id.trim()).filter(Boolean))];
    const graphics: Record<string, SymbolGraphic> = {};
    const batchSize = 20;
    for (let i = 0; i < uniqueIds.length; i += batchSize) {
      await Promise.all(uniqueIds.slice(i, i + batchSize).map(async id => {
        let request = requests.get(id);
        if (!request) {
          request = fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/library/components/${encodeURIComponent(id)}`)
            .then(async response => response.ok ? librarySymbolGraphic(id, await response.json()) : null)
            .catch(() => null);
          requests.set(id, request);
        }
        const graphic = await request;
        if (graphic) graphics[id] = graphic;
        else if (requests.get(id) === request) requests.delete(id);
      }));
    }
    if (requests !== symbolRequests.current) return {};
    if (Object.keys(graphics).length > 0) {
      setSymbolGraphics(prev => ({ ...prev, ...graphics }));
      setSymbolGraphicsVersion(v => v + 1);
    }
    return graphics;
  }

  // Legacy wrapper — kept for backward compat with existing callers.
  // Lightweight catalog loaded from the new component-based library.
  // Each component entry provides symbol metadata without full geometry.
  const loadSymbolIndex = useCallback(async () => {
    const request = ++indexRequest.current;
    setIndexState('loading');
    try {
      const entries = await loadComponentIndex();
      if (request !== indexRequest.current) return;
      setSymbolIndex(entries);
      setIndexState('ready');
    } catch {
      if (request === indexRequest.current) setIndexState('error');
    }
  }, []);

  useEffect(() => {
    if (!browsing) return;
    void loadSymbolIndex();
    const unsubscribe = onComponentIndexInvalidated(loadSymbolIndex);
    return () => {
      unsubscribe();
      ++indexRequest.current;
    };
  }, [browsing, loadSymbolIndex]);

  /// Search the component library on the backend by id / name / tags.
  /// Returns up to `limit` matching entries.
  const searchSymbols = useCallback(async (query: string, limit = 200): Promise<SymbolIndexEntry[]> => {
    const q = query.trim().toLowerCase();
    const local = adopted.filter(r => [r.key,r.name,r.library,r.footprint].some(s => s?.toLowerCase().includes(q)));
    const global = await searchComponents(query, limit);
    return [...local,...global.filter(r => !local.some(a => a.key === r.key))].slice(0,limit);
  }, [adopted]);


  // Ensure the full graphics for a component are loaded by its slug ID.
  // Drop every cached symbol and reload from scratch using component IDs.
  async function reloadSymbolData() {
    symbolRequests.current = new Map();
    setSymbolGraphics({});

    // Collect unique component IDs from the project's symbol_refs
    const ids = new Set<string>();
    for (const component of project?.schematic.components ?? []) {
      const id = componentIdFromSymbolRef(component.symbol_ref);
      if (id) ids.add(id);
    }

    await Promise.all([
      loadSymbolIndex(),
      loadSymbolGraphics(Array.from(ids)),
    ]);
  }

  async function searchKicadFootprints(query: string) {
    const q = query.trim();
    if (q.length < 2) {
      setKicadFootprintHints([]);
      return;
    }
    try {
      const response = await fetch(`/api/v1/footprints?query=${encodeURIComponent(q)}`);
      if (response.ok) {
        const list = (await response.json()) as string[];
        setKicadFootprintHints(list.slice(0, 200));
      }
    } catch {
      // ignore
    }
  }

  async function loadLibraryParts() {
    setLoadingLibrary(true);
    setStatus({ ja: 'プロジェクトのコンポーネントを読み込み中...', en: 'Loading project components…' });
    try {
      // Only load components referenced by the current project — not all 15K components.
      const symbolRefs = new Set(
        (project?.schematic.components ?? [])
          .map((c) => componentIdFromSymbolRef(c.symbol_ref))
          .filter(Boolean) as string[]
      );
      if (symbolRefs.size === 0) {
        setLibraryParts([]);
        setStatus({ ja: 'プロジェクトにコンポーネントがありません', en: 'The project has no components.' });
        setLoadingLibrary(false);
        return;
      }
      const parts: LibraryPart[] = [];
      for (const id of symbolRefs) {
        try {
          const resp = await fetch(`/api/v1/projects/${encodeURIComponent(projectId)}/library/components/${encodeURIComponent(id)}`);
          if (!resp.ok) continue;
          const c = await resp.json() as any;
          parts.push({
            id: c.id,
            supplier: 'component',
            supplier_part_number: c.id,
            manufacturer: c.manufacturer ?? null,
            mpn: c.mpn ?? null,
            symbol_ref: c.id,
            footprint_ref: c.footprint?.name ?? null,
            model_3d_ref: null,
            footprint_model: null,
            pins: [] as any[],
            added_at: '',
          } as unknown as LibraryPart);
        } catch { /* skip */ }
      }
      setLibraryParts(parts);
      setStatus({ ja: `${parts.length} 個のコンポーネントを読み込みました`, en: `Components loaded: ${parts.length}` });
    } catch {
      setStatus({ ja: 'コンポーネント読み込み失敗', en: 'Could not load components.' });
    } finally {
      setLoadingLibrary(false);
    }
  }

  /// Pull a symbol's geometry into the cache without placing anything, so a
  /// part being carried on the cursor can be drawn as itself rather than as a
  /// nameless box. A symbol picked out of a search has never been loaded.
  async function ensureSymbolGraphic(symbolKey: string) {
    const { base } = parseSymbolRef(symbolKey.trim());
    if (!base || symbolGraphics[base]) {
      return;
    }
    const id = componentIdFromSymbolRef(base);
    if (id) {
      await loadSymbolGraphics([id]);
    }
  }

  return {
    loadSymbolGraphics, libraryParts, symbolLibraryItems, availableFootprints,
    availableSymbols, symbolGraphics, symbolGraphicsVersion, symbolIndex,
    loadingLibrary, indexState, searchSymbols,
    reloadSymbolData, searchKicadFootprints, loadLibraryParts, ensureSymbolGraphic,
  };
}
