import type { SchematicNetLine } from './types';
import type { routeFromPoints } from './netRouting';

export type SchematicRenderRoute = { line: SchematicNetLine; route: ReturnType<typeof routeFromPoints> };
