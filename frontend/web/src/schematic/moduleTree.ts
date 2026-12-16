import type { HierarchySummaryDto } from './types';

type Module = HierarchySummaryDto['modules'][number];
type Instance = HierarchySummaryDto['instances'][number];
export type SheetNode = {
  module: Module;
  instances: Instance[];
  path: string[];
  key: string;
  detached: boolean;
  children: SheetNode[];
};

const numeric = new Intl.Collator('en', { numeric: true, sensitivity: 'base' });

export function moduleTree(hierarchy: HierarchySummaryDto | null): SheetNode[] {
  if (!hierarchy) return [];
  const { top_module_id: top, modules, instances } = hierarchy;
  const byId = new Map(modules.map((m) => [m.id, m]));
  const edges = new Map<string, Map<string, Instance[]>>();
  const attached = new Set<string>();
  for (const inst of instances) {
    if (!byId.has(inst.parent_module_id) || !byId.has(inst.module_id)) continue;
    const children = edges.get(inst.parent_module_id) ?? new Map<string, Instance[]>();
    const refs = children.get(inst.module_id) ?? [];
    refs.push(inst);
    children.set(inst.module_id, refs);
    edges.set(inst.parent_module_id, children);
    attached.add(inst.module_id);
  }
  function order(a: string, b: string) {
    const first = byId.get(a)!.name,
      second = byId.get(b)!.name;
    return (
      Number(/^\d/.test(second)) - Number(/^\d/.test(first)) ||
      numeric.compare(first, second) ||
      a.localeCompare(b)
    );
  }
  const seen = new Set<string>();
  function visit(id: string, parents: string[], detached: boolean): SheetNode {
    const path = [...parents, id];
    const refs = edges.get(parents[parents.length - 1])?.get(id) ?? [];
    const children = seen.has(id)
      ? []
      : Array.from(edges.get(id)?.keys() ?? [])
          .filter((child) => !path.includes(child))
          .sort(order);
    seen.add(id);
    return {
      module: byId.get(id)!,
      instances: refs.sort((a, b) => numeric.compare(a.refdes, b.refdes)),
      path,
      key: JSON.stringify(path),
      detached,
      children: children.map((child) => visit(child, path, detached)),
    };
  }
  const roots = byId.has(top) ? [visit(top, [], false)] : [];
  const ids = Array.from(byId.keys()).sort(order);
  for (const id of [...ids.filter((id) => !attached.has(id)), ...ids]) {
    if (!seen.has(id)) roots.push(visit(id, [], true));
  }
  return roots;
}

export function filterTree(nodes: SheetNode[], query: string): SheetNode[] {
  const q = query.toLowerCase().trim();
  if (!q) return nodes;
  return nodes.flatMap((n) => {
    const children = filterTree(n.children, q);
    const match = [n.module.name, ...n.instances.map((i) => i.refdes)].some((s) =>
      s.toLowerCase().includes(q),
    );
    return match || children.length ? [{ ...n, children }] : [];
  });
}
