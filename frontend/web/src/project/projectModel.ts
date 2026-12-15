import type { SchematicModuleDto } from '../schematic/types';
import type { BoardDto } from '../pcb/boardSync';
import type { CadImportReport } from '../ImportReport';

type ComponentDto = {
  id: string;
  refdes: string;
  value: string;
  footprint_ref: string | null;
};

export type ProjectDto = {
  info?: import('../project/ProjectSettings').ProjectInfo;
  import_report?: CadImportReport | null;
  id: string;
  name: string;
  schematic: {
    components: ComponentDto[];
    nets: Array<{ name: string; pins: string[] }>;
    layout?: SchematicModuleDto['layout'];
  };
  board: BoardDto & { footprints: string[] };
  constraints: {
    rules: string[];
  };
};

export function projectForActiveModule(
  project: ProjectDto | null,
  module: SchematicModuleDto | null,
  childModuleActive: boolean,
): ProjectDto | null {
  if (!project || !childModuleActive) return project;
  // Never mount the top projection against a child module's layout endpoint
  // while that child definition is still loading.
  if (!module) return null;
  return {
    ...project,
    schematic: {
      components: module.components,
      // Instance and module-port endpoints are intentionally not drawn until H4.2.
      nets: module.nets.map((net) => ({
        name: net.name,
        pins: net.endpoints
          .filter((endpoint) => endpoint.kind === 'component_pin')
          .map((endpoint) => `${endpoint.component_id}:${endpoint.pin}`),
      })),
      layout: module.layout,
    },
  };
}
