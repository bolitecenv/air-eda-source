import type { BoardDto } from './boardSync';

type Edit<T> = { before: T | null; after: T | null };

// The canvas normalizes defaults and hides server-only fields. Compare two canvas
// representations to find user intent, but guard the exact record that was read.
function collection<T extends object>(raw: T[], base: T[], next: T[], key: (row: T) => string) {
  const index = (rows: T[]) => new Map(rows.map(row => [key(row), row]));
  const originals = index(raw), previous = index(base), updated = index(next);
  const edits: Edit<T>[] = [];
  if (updated.size !== next.length || previous.size !== base.length || originals.size !== raw.length) {
    throw new Error('Cannot save a PCB collection with duplicate IDs');
  }
  for (const id of previous.keys()) {
    if (!updated.has(id)) {
      const before = originals.get(id);
      if (before) edits.push({ before, after: null });
      originals.delete(id);
    }
  }
  for (const [id, row] of updated) {
    const old = previous.get(id);
    if (row === old || JSON.stringify(row) === JSON.stringify(old)) continue;
    const before = originals.get(id) ?? null;
    const after = { ...(before ?? row) };
    for (const field of Object.keys({ ...old, ...row }) as (keyof T)[]) {
      if (!old || JSON.stringify(old[field]) !== JSON.stringify(row[field])) {
        if (field in row) after[field] = row[field];
        else delete after[field];
      }
    }
    edits.push({ before, after });
    originals.set(id, after);
  }
  return { edits, written: [...originals.values()] };
}

export function prepareBoardEdits(raw: BoardDto, base: BoardDto, next: BoardDto) {
  const edits: Record<string, unknown> = {};
  const written: BoardDto = { ...raw };
  function add<K extends 'parts' | 'traces' | 'vias' | 'texts' | 'zones' | 'net_settings'>(field: K) {
    if (base[field] === next[field]) return;
    type Row = NonNullable<BoardDto[K]>[number];
    const result = collection<Row>(raw[field] ?? [], base[field] ?? [], next[field] ?? [],
      row => 'id' in row ? row.id : row.net_name);
    if (result.edits.length) {
      edits[field] = result.edits;
      // The rows in this collection all came from the same field K.
      written[field] = result.written as BoardDto[K];
    }
  }
  add('parts'); add('traces'); add('vias'); add('texts'); add('zones'); add('net_settings');
  if (next.layer_count !== base.layer_count) {
    edits.layer_count = { before: raw.layer_count ?? 2, after: next.layer_count };
    written.layer_count = next.layer_count;
  }
  return { edits, written };
}
