import type { SchematicAnnotationDto, SchematicPageDto, SchematicPoint } from './types';

/** All overlays restored together when adopting server history. */
export type LayoutHistorySnapshot = {
  labels: Record<string, SchematicPoint>;
  page: SchematicPageDto | null;
  annotations: Record<string, SchematicAnnotationDto>;
};

export type LayoutHistoryAdapter = {
  capture: () => LayoutHistorySnapshot;
  /** The server already persisted undo/redo; writing it back would add history. */
  apply: (snapshot: LayoutHistorySnapshot, options?: { persist?: boolean }) => Promise<void> | void;
};
