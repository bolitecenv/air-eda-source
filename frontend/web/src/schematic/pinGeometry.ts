/** Server-resolved pin geometry used by schematic rendering and interaction. */
export type PinAnchor = { pin: string; x: number; y: number };

/** Normalize component display rotation without deriving electrical geometry. */
export function normalizeRotation(value: number): number {
  return ((value % 360) + 360) % 360;
}
