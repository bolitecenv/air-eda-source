import { cloudCall } from '../local/cloudWorkspace';
import { officialBytes, validStep, type OfficialStep } from '../pcb/rendering/officialStep';
import { jsonRequest, workspaceApi } from '../project/workspaceApi';
import { catalog, type Source } from './managedCatalog';

type Link = {
  footprint: string;
  path: string;
  origin: string;
  asset?: string;
  contribution_id?: string;
  sync_origin?: string | null;
  pin?: OfficialStep;
  license?: string;
  attribution?: string;
};
export type LibraryModel = Omit<Link, 'footprint'> & { key: string; footprints: string[] };

async function projectLinks(source: Source): Promise<Link[]> {
  const { pinned } = await catalog(source);
  const links: Link[] = [];
  const entries = Object.entries(pinned?.footprints ?? {});
  // Earlier archives have geometry and placement but no official revision pinned.
  for (let i = 0; i < entries.length; i += 8) {
    await Promise.all(
      entries.slice(i, i + 8).map(async ([footprint, record]) => {
        const pin =
          record.official_3d ??
          (await workspaceApi<OfficialStep | null>(
            '/api/v1/local-library/official-model',
            jsonRequest('POST', { ...record, ref: footprint }),
          ));
        if (validStep(pin))
          links.push({
            footprint,
            path: pin.path,
            pin,
            origin: 'KiCad公式',
            license: 'CC BY-SA 4.0 + KiCad design exception',
            attribution: 'KiCad Library team and contributors',
          });
        else if (record.model_3d?.source_path)
          links.push({
            footprint,
            path: record.model_3d.source_path,
            origin: 'モデル参照',
            license: record.attribution?.license,
            attribution: record.attribution?.source,
          });
      }),
    );
  }
  return links;
}

export async function modelsFor(source: Source): Promise<LibraryModel[]> {
  const links =
    source.place === 'project'
      ? await projectLinks(source)
      : source.place === 'server' && !source.hosted
        ? await cloudCall<Link[]>('library-models')
        : await workspaceApi<Link[]>('/api/v1/library/models');
  const grouped = new Map<string, LibraryModel>();
  for (const link of links) {
    if (!link.path || !link.footprint) continue;
    const key = JSON.stringify([
      link.origin,
      link.pin?.commit,
      link.pin?.sha256 || link.asset || link.path,
      link.license,
      link.attribution,
    ]);
    const model = grouped.get(key);
    if (model) model.footprints.push(link.footprint);
    else grouped.set(key, { ...link, key, footprints: [link.footprint] });
  }
  return Array.from(grouped.values()).sort((a, b) => a.path.localeCompare(b.path));
}

export async function previewBytes(model: LibraryModel, source: Source) {
  if (validStep(model.pin)) return officialBytes(model.pin, true);
  if (!model.asset) return null;
  if (source.place === 'server' && !source.hosted)
    return cloudCall<ArrayBuffer>('library-model-file', model.asset);
  const res = await fetch(`/api/v1/models3d/${encodeURIComponent(model.asset)}`);
  if (!res.ok) throw new Error(`モデル取得エラー HTTP ${res.status}`);
  return res.arrayBuffer();
}
