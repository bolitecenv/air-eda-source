import { useCallback, useEffect, useState } from 'react';
import type { HierarchySummaryDto, SchematicModuleDto } from './types';

function normalizeModule(module: SchematicModuleDto): SchematicModuleDto {
  return {
    ...module,
    interface_version: module.interface_version ?? 1,
    ports: Array.isArray(module.ports) ? module.ports : [],
    components: Array.isArray(module.components) ? module.components : [],
    instances: Array.isArray(module.instances) ? module.instances : [],
    nets: Array.isArray(module.nets) ? module.nets : [],
    // Rebuilt field by field so a module stored before any one of these
    // existed still loads. Every field the layout carries has to be listed:
    // one left out is not defaulted, it is *dropped*, and the sheet then
    // reports it as deleted. Annotations were missing here, which is why a
    // rectangle, a note or a loose wire drawn inside a module came back empty
    // on the next load while sitting safely on the server the whole time.
    layout: {
      ...module.layout,
      symbol_units: module.layout?.symbol_units ?? {},
      components: module.layout?.components ?? {},
      instances: module.layout?.instances ?? {},
      labels: module.layout?.labels ?? {},
      page: module.layout?.page ?? null,
      annotations: module.layout?.annotations ?? {},
    },
  };
}

export function useHierarchyNavigation(projectId: string) {
  const [hierarchy, setHierarchy] = useState<HierarchySummaryDto | null>(null);
  const [activeModuleId, setActiveModuleId] = useState<string | null>(null);
  const [moduleCache, setModuleCache] = useState<Record<string, SchematicModuleDto>>({});
  const [refreshToken, setRefreshToken] = useState(0);
  const refresh = useCallback(() => setRefreshToken((value) => value + 1), []);

  useEffect(() => {
    let cancelled = false;
    void fetch(`/api/v1/projects/${projectId}/hierarchy`)
      .then((response) => (response.ok ? response.json() : null))
      .then((next: HierarchySummaryDto | null) => {
        if (cancelled || !next) return;
        setHierarchy(next);
        setActiveModuleId((current) => current && (current === next.top_module_id || next.modules.some((m) => m.id === current)) ? current : next.top_module_id);
      })
      .catch(() => {
        if (!cancelled) setHierarchy(null);
      });
    return () => { cancelled = true; };
  }, [projectId, refreshToken]);

  useEffect(() => {
    if (!activeModuleId) {
      return;
    }
    let cancelled = false;
    const loadModule = async (moduleId: string): Promise<SchematicModuleDto | null> => {
      const response = await fetch(`/api/v1/projects/${projectId}/modules/${encodeURIComponent(moduleId)}`);
      if (!response.ok) return null;
      return normalizeModule(await response.json() as SchematicModuleDto);
    };

    void loadModule(activeModuleId)
      .then(async (activeModule) => {
        if (cancelled || !activeModule) return;
        const referencedIds = Array.from(new Set(activeModule.instances.map((instance) => instance.module_id)));
        const referencedModules = await Promise.all(referencedIds.map((moduleId) => loadModule(moduleId)));
        if (cancelled) return;
        setModuleCache((current) => {
          const next = { ...current, [activeModule.id]: activeModule };
          for (const module of referencedModules) {
            if (module) next[module.id] = module;
          }
          return next;
        });
      })
      .catch(() => {
        if (!cancelled) setModuleCache((current) => {
          const { [activeModuleId]: _missing, ...remaining } = current;
          return remaining;
        });
      });
    return () => { cancelled = true; };
  }, [activeModuleId, projectId, refreshToken]);

  return {
    hierarchy,
    activeModuleId,
    activeModule: activeModuleId ? moduleCache[activeModuleId] ?? null : null,
    moduleCache,
    setActiveModuleId,
    refresh,
  };
}
