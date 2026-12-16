import type { TextLookup } from '../common/catalog';
import { cloudCall } from '../local/cloudWorkspace';
import { jsonRequest, workspaceApi } from '../project/workspaceApi';

// Sources also arrive from older local library servers. Keep the original values for grouping.
const originKeys = new Map([
  ['プロジェクト', 'library.project'], ['AIR-edaサーバー', 'library.server'],
  ['KiCad公式', 'library.official'], ['モデル参照', 'library.reference'],
]);
export function originLabel(origin: string, t: TextLookup) {
  const key = originKeys.get(origin);
  return key ? t(key) : origin;
}
export function familyLabel(value: string, t: TextLookup) {
  return value === '未分類' ? t('library.other') : value;
}

export type Kind = 'symbol' | 'footprint';
export type Place = 'pc' | 'server' | 'project';
export type Row = {
  kind: Kind;
  id: string;
  name: string;
  family: string;
  origin: string;
  footprint?: string | null;
};
export type Definition = Record<string, any>;
export type Item = { kind: Kind; id: string; record: Definition };
export type Source = { place: Place; hosted: boolean; project?: string };
type Index = { id: string; name: string; category: string; tags: string[]; footprint: string };
export type Diff = { kind: Kind; id: string; status: 'new' | 'same' | 'changed'; fields: string[] };
export type Review = { items: Diff[]; revision: string };
type ProjectParts = { components?: Record<string, Definition>; footprints?: Record<string, Definition> };
export const rowKey = (row: Pick<Row, 'kind' | 'id'>) => row.kind + '/' + row.id;

function family(name: string, fallback = '未分類') {
  return name.includes(':') ? name.split(':')[0] : fallback;
}
export async function catalog(s: Source): Promise<{ rows: Row[]; pinned?: ProjectParts }> {
  if (s.place === 'pc') return { rows: await workspaceApi<Row[]>('/api/v1/local-library/catalog') };
  if (s.place === 'project') {
    if (!s.project) return { rows: [] };
    const project = await workspaceApi<{ library: ProjectParts }>(
      `/api/v1/projects/${encodeURIComponent(s.project)}`,
    );
    const pinned = project.library;
    const rows: Row[] = [];
    for (const [id, r] of Object.entries(pinned.components ?? {}))
      rows.push({
        kind: 'symbol',
        id,
        name: r.name || id,
        family: family(r.name || id, r.category),
        origin: 'プロジェクト',
        footprint: r.footprint?.name,
      });
    for (const id of Object.keys(pinned.footprints ?? {}))
      rows.push({ kind: 'footprint', id, name: id, family: family(id), origin: 'プロジェクト' });
    return { rows, pinned };
  }
  const rows: Row[] = [];
  let offset = 0;
  for (;;) {
    const page: { components: Index[]; total: number } = s.hosted
      ? await workspaceApi('/api/v1/components?limit=1000&offset=' + offset)
      : await cloudCall('library-components', offset);
    for (const c of page.components)
      rows.push({
        kind: 'symbol',
        id: c.id,
        name: c.name || c.id,
        family: family(c.name || c.id, c.category),
        origin: 'AIR-edaサーバー',
        footprint: c.footprint,
      });
    offset += page.components.length;
    if (!page.components.length || offset >= page.total) break;
  }
  const seen = new Set<string>();
  for (;;) {
    const refs = s.hosted
      ? await workspaceApi<string[]>('/api/v1/footprints?limit=50000&offset=' + seen.size)
      : await cloudCall<string[]>('library-footprints', seen.size);
    for (const id of refs) {
      if (seen.has(id))
        throw new Error('一覧が変わったか、サーバーが分割取得に未対応です。再読み込みしてください。');
      seen.add(id);
      rows.push({ kind: 'footprint', id, name: id, family: family(id), origin: 'AIR-edaサーバー' });
    }
    if (refs.length < 50000) break;
  }
  return { rows };
}
export async function definition(
  s: Source,
  kind: Kind,
  id: string,
  pinned?: ProjectParts,
): Promise<Definition> {
  if (s.place === 'project') {
    const record = (kind === 'symbol' ? pinned?.components : pinned?.footprints)?.[id];
    if (!record) throw new Error('プロジェクトに定義がありません: ' + id);
    return record;
  }
  if (s.place === 'server' && !s.hosted)
    return cloudCall(kind === 'symbol' ? 'library-symbol' : 'library-footprint', id);
  const encoded = encodeURIComponent(id);
  return workspaceApi(kind === 'symbol' ? `/api/v1/components/${encoded}` : `/api/v1/footprints/geometry?ref=${encoded}`);
}
export async function collect(s: Source, rows: Row[], pinned?: ProjectParts): Promise<Item[]> {
  const records = new Map<string, Promise<Item>>();
  const load = (kind: Kind, id: string) => {
    const k = rowKey({ kind, id });
    if (!records.has(k))
      records.set(
        k,
        definition(s, kind, id, pinned).then((record) => ({ kind, id, record })),
      );
    return records.get(k)!;
  };
  for (let i = 0; i < rows.length; i += 6) {
    await Promise.all(
      rows.slice(i, i + 6).map(async (row) => {
        const { record } = await load(row.kind, row.id);
        if (row.kind === 'symbol' && record.footprint?.name) await load('footprint', record.footprint.name);
      }),
    );
  }
  return Promise.all(records.values());
}
export function review(items: Item[], place: Place, expected?: string): Promise<Review> {
  return workspaceApi(
    '/api/v1/local-library/transfer',
    jsonRequest('POST', { items, source: place === 'project' ? 'project' : 'server', expected }),
  );
}
