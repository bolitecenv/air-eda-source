export type Folder = { name: string; module_ids: string[] };
export type Navigation = { folders: Folder[]; unfiled: string[] };
export type NavigationData = {
  revision: string;
  navigation: Navigation;
  suggestion: Navigation;
  checks: Record<string, { errors: number; warnings: number; issues: { code: string; message: string }[] }>;
};

export type DragItem = { sheet: string } | { folder: number };
export function moveItem(nav: Navigation, item: DragItem, target: number, before?: string): Navigation {
  const folders = nav.folders.slice();
  if ('folder' in item) {
    const from = item.folder;
    if (from === target || !folders[from]) return nav;
    const [src] = folders.splice(from, 1);
    folders.splice(target < 0 ? folders.length : target, 0, src);
    return { ...nav, folders };
  }
  const id = item.sheet;
  if (
    before === id ||
    target >= folders.length ||
    ![nav.unfiled, ...folders.map((f) => f.module_ids)].some((ids) => ids.includes(id))
  )
    return nav;
  const next = {
    folders: folders.map((f) => ({ ...f, module_ids: f.module_ids.filter((v) => v !== id) })),
    unfiled: nav.unfiled.filter((v) => v !== id),
  };
  const ids = target < 0 ? next.unfiled : next.folders[target].module_ids;
  const pos = before ? ids.indexOf(before) : -1;
  ids.splice(pos < 0 ? ids.length : pos, 0, id);
  return next;
}

export function removeFolder(nav: Navigation, index: number): Navigation {
  return {
    folders: nav.folders.filter((_, i) => i !== index),
    unfiled: [...nav.unfiled, ...nav.folders[index].module_ids],
  };
}
