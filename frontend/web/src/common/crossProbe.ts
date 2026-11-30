/// A placed part named the way the schematic knows it: the component id, on
/// the module sheet reached through `instanceIds` from the top.
export type CrossProbeTarget = { instanceIds: string[]; componentId: string };

/// Parse a board part's `component_path` — `/top(/i/<instance>)*/c/<component>`,
/// segments percent-encoded — into the sheet walk that finds it. Anything
/// else is not a path this editor wrote, so it is not guessed at.
export function parseComponentPath(path: string): CrossProbeTarget | null {
  const segments = path.split('/');
  if (segments[0] !== '' || segments[1] !== 'top') return null;
  const instanceIds: string[] = [];
  for (let index = 2; index + 1 < segments.length; index += 2) {
    const kind = segments[index];
    let value: string;
    try {
      value = decodeURIComponent(segments[index + 1]);
    } catch {
      return null;
    }
    if (kind === 'i') {
      instanceIds.push(value);
    } else if (kind === 'c' && index + 2 === segments.length) {
      return { instanceIds, componentId: value };
    } else {
      return null;
    }
  }
  return null;
}

/// The module whose sheet draws the target: follow each instance from the
/// top module to the module it instantiates.
export async function resolveCrossProbeModule(
  topModuleId: string,
  instanceIds: readonly string[],
  loadInstances: (moduleId: string) => Promise<ReadonlyArray<{ id: string; module_id: string }> | null>,
): Promise<string | null> {
  let moduleId = topModuleId;
  for (const instanceId of instanceIds) {
    const instances = await loadInstances(moduleId);
    const instance = instances?.find((item) => item.id === instanceId);
    if (!instance) return null;
    moduleId = instance.module_id;
  }
  return moduleId;
}
