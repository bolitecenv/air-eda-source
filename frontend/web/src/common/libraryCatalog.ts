/// The two shared libraries — symbols (the component index) and footprints —
/// as the browser dialog sees them: loaded once, grouped into a category tree,
/// and searchable. Used by the schematic's "Add parts" dialog and by the
/// symbol / footprint editors' "Open" dialog, so both browse the same tree.

import type { BrowserCategory } from './LibraryBrowserModal';

export type SymbolCategory = 'power' | 'mcu' | 'transistor' | 'ic' | 'passive' | 'diode' | 'connector' | 'switch' | 'other';

/** Lightweight symbol metadata from `/api/v1/components`. */
export type SymbolIndexEntry = {
  key: string;
  /// The component's display name ("2-Pole Screw Terminal Block").
  name?: string;
  library: string;
  reference: string;
  footprint: string | null;
  pin_count: number;
  /// Catalog bucket the backend assigned, so every client groups symbols the
  /// same way.
  category: SymbolCategory;
};

export type SymbolCatalogEntry = {
  key: string;
  name: string;
  library: string;
  shortName: string;
  reference: string;
  footprint: string | null;
  pinCount: number;
};

export type SymbolSubgroup = {
  id: string;
  label: string;
  items: SymbolCatalogEntry[];
};

export type SymbolCategoryBucket = {
  id: SymbolCategory;
  label: string;
  items: SymbolCatalogEntry[];
  groups: SymbolSubgroup[];
};

const SYMBOL_CATEGORY_ORDER: SymbolCategory[] = ['power', 'mcu', 'transistor', 'ic', 'passive', 'diode', 'connector', 'switch', 'other'];

function getSymbolCategoryLabel(category: SymbolCategory): string {
  switch (category) {
    case 'power':
      return 'Power';
    case 'mcu':
      return 'MCU';
    case 'transistor':
      return 'Transistor';
    case 'ic':
      return 'IC';
    case 'passive':
      return 'Passive';
    case 'diode':
      return 'Diode';
    case 'connector':
      return 'Connector';
    case 'switch':
      return 'Switch';
    default:
      return 'Other';
  }
}

const SYMBOL_CATEGORIES: ReadonlySet<string> = new Set<SymbolCategory>([
  'power',
  'mcu',
  'transistor',
  'ic',
  'passive',
  'diode',
  'connector',
  'switch',
  'other',
]);

/// The backend files components under finer names than the browser's top
/// level (resistor, capacitor, led, regulator…). Those map onto a top-level
/// category here; the fine name stays as the group inside it. Without this,
/// two thirds of the library landed in "Other".
const CATEGORY_ALIASES: Record<string, SymbolCategory> = {
  resistor: 'passive',
  capacitor: 'passive',
  inductor: 'passive',
  crystal: 'passive',
  fuse: 'passive',
  led: 'diode',
  regulator: 'power',
  logic: 'ic',
  memory: 'ic',
};

/// Normalise a backend-assigned category string to the catalog bucket type.
/// Unknown values fall back to "other" so a forward-incompatible backend never
/// breaks the browser.
export function normalizeSymbolCategory(value: string | null | undefined): SymbolCategory {
  if (!value) return 'other';
  if (SYMBOL_CATEGORIES.has(value)) return value as SymbolCategory;
  return CATEGORY_ALIASES[value] ?? 'other';
}

export function buildSymbolCategoryBuckets(indexEntries: SymbolIndexEntry[]): SymbolCategoryBucket[] {
  // Each entry keeps its own category through the sort. Sorting first and then
  // reading the category by index used to file symbols under their neighbour's
  // category.
  const entries = indexEntries
    .map((entry) => ({
      category: normalizeSymbolCategory(entry.category),
      item: {
        key: entry.key,
        name: entry.name || (entry.key.includes(':') ? entry.key.split(':').slice(1).join(':') : entry.key),
        library: entry.library || (entry.key.includes(':') ? entry.key.split(':', 1)[0] : 'Curated'),
        shortName: entry.key.includes(':') ? entry.key.split(':').slice(1).join(':') : entry.key,
        reference: (entry.reference || 'U').trim() || 'U',
        footprint: entry.footprint || null,
        pinCount: entry.pin_count,
      } satisfies SymbolCatalogEntry,
    }))
    .sort((left, right) => left.item.key.localeCompare(right.item.key));

  const categoryMap = new Map<SymbolCategory, SymbolCatalogEntry[]>();
  for (const { category, item } of entries) {
    const bucket = categoryMap.get(category) ?? [];
    bucket.push(item);
    categoryMap.set(category, bucket);
  }

  return SYMBOL_CATEGORY_ORDER.flatMap((category) => {
    const items = categoryMap.get(category);
    if (!items || items.length === 0) {
      return [];
    }

    const subgroupMap = new Map<string, SymbolSubgroup>();
    for (const item of items) {
      const subgroupId = `lib:${item.library}`;
      const existing = subgroupMap.get(subgroupId);
      if (existing) {
        existing.items.push(item);
      } else {
        subgroupMap.set(subgroupId, {
          id: subgroupId,
          label: item.library,
          items: [item],
        });
      }
    }

    const groups = Array.from(subgroupMap.values())
      .map((group) => ({
        ...group,
        items: [...group.items].sort((left, right) => left.shortName.localeCompare(right.shortName)),
      }))
      .sort((left, right) => right.items.length - left.items.length || left.label.localeCompare(right.label));

    return [{
      id: category,
      label: getSymbolCategoryLabel(category),
      items,
      groups,
    }];
  });
}

// ── Loading ───────────────────────────────────────────────────────────

type ComponentRecord = {
  id: string;
  name: string;
  category: string;
  pin_count: number;
  designator_prefix: string;
  footprint: string;
};

function toIndexEntry(c: ComponentRecord): SymbolIndexEntry {
  return {
    key: c.id,
    name: c.name,
    library: c.name?.includes(':') ? c.name.split(':', 1)[0] || c.category : c.category,
    reference: c.designator_prefix || 'U',
    footprint: c.footprint || null,
    pin_count: c.pin_count || 0,
    category: normalizeSymbolCategory(c.category),
  };
}

const COMPONENT_PAGE_SIZE = 20000;

let componentIndex: Promise<SymbolIndexEntry[]> | null = null;
const componentIndexListeners = new Set<() => void>();

async function fetchComponentIndex(): Promise<SymbolIndexEntry[]> {
  const entries: SymbolIndexEntry[] = [];
  do {
    const response = await fetch(`/api/v1/components?limit=${COMPONENT_PAGE_SIZE}&offset=${entries.length}`);
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const { components, total } = await response.json() as { components: ComponentRecord[]; total: number };
    entries.push(...components.map(toIndexEntry));
    if (!components.length || entries.length >= total) return entries;
  } while (true);
}

/// Loaded once per page and shared; a failed load is retried next time.
export function loadComponentIndex(): Promise<SymbolIndexEntry[]> {
  if (!componentIndex) {
    const request = fetchComponentIndex().catch((error) => {
      if (componentIndex === request) componentIndex = null;
      throw error;
    });
    componentIndex = request;
  }
  return componentIndex;
}

export function onComponentIndexInvalidated(listener: () => void) {
  componentIndexListeners.add(listener);
  return () => { componentIndexListeners.delete(listener); };
}

/// The library changed (a symbol was created or renamed): load it afresh next time.
export function invalidateComponentIndex() {
  componentIndex = null;
  componentIndexListeners.forEach(listener => listener());
}

/// Backend search over id / name / tags, independent of any category.
export async function searchComponents(query: string, limit: number): Promise<SymbolIndexEntry[]> {
  const q = query.trim();
  if (!q) return [];
  try {
    const response = await fetch(`/api/v1/components?q=${encodeURIComponent(q)}&limit=${limit}`);
    if (!response.ok) return [];
    const data = await response.json() as { components?: ComponentRecord[] };
    return (data.components ?? []).map(toIndexEntry);
  } catch {
    return [];
  }
}

/// Symbols as browser categories: category, then library, then symbols.
export function symbolBrowserCategories(index: SymbolIndexEntry[]): BrowserCategory<SymbolCatalogEntry>[] {
  return buildSymbolCategoryBuckets(index).map((bucket) => ({
    id: bucket.id,
    label: bucket.label,
    count: bucket.items.length,
    groups: bucket.groups.map((group) => ({ id: group.id, label: group.label, rows: group.items })),
  }));
}

export function symbolCatalogEntry(entry: SymbolIndexEntry): SymbolCatalogEntry {
  return buildSymbolCategoryBuckets([entry])[0].items[0];
}

// Footprints

/// One footprint, split from its KiCad reference "Library:Name".
export type FootprintEntry = { ref: string; library: string; name: string };

let footprintIndex: Promise<FootprintEntry[]> | null = null;

export function loadFootprintIndex(): Promise<FootprintEntry[]> {
  footprintIndex ??= fetch('/api/v1/footprints?limit=50000')
    .then(async (response) => {
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const refs = await response.json() as string[];
      return refs.map((ref) => {
        const colon = ref.indexOf(':');
        return colon < 0
          ? { ref, library: '(no library)', name: ref }
          : { ref, library: ref.slice(0, colon), name: ref.slice(colon + 1) };
      });
    })
    .catch((error) => {
      footprintIndex = null;
      throw error;
    });
  return footprintIndex;
}

export function invalidateFootprintIndex() {
  footprintIndex = null;
}

/// KiCad names its footprint libraries "<Family>_<Variant>" (Package_QFP,
/// Connector_PinHeader_2.54mm, Resistor_SMD), so the family is the category and
/// the library is the group.
export function footprintBrowserCategories(entries: FootprintEntry[]): BrowserCategory<FootprintEntry>[] {
  const families = new Map<string, Map<string, FootprintEntry[]>>();
  for (const entry of entries) {
    const family = entry.library.split('_')[0] || entry.library;
    const libraries = families.get(family) ?? new Map<string, FootprintEntry[]>();
    const rows = libraries.get(entry.library) ?? [];
    rows.push(entry);
    libraries.set(entry.library, rows);
    families.set(family, libraries);
  }
  return [...families.entries()]
    .map(([family, libraries]) => {
      const groups = [...libraries.entries()]
        .map(([library, rows]) => ({
          id: `lib:${library}`,
          label: library,
          rows: rows.sort((a, b) => a.name.localeCompare(b.name)),
        }))
        .sort((a, b) => a.label.localeCompare(b.label));
      return { id: family, label: family, count: groups.reduce((n, g) => n + g.rows.length, 0), groups };
    })
    .sort((a, b) => b.count - a.count || a.label.localeCompare(b.label));
}
