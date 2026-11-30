import { useState, type MouseEvent } from 'react';
import type { SchematicNetLine, SchematicPoint } from './types';

/** Shared wire hover readout; it does not change selection or saved layout. */
export function useSchematicWireHover(rawCanvasPoint: (event: MouseEvent<SVGElement>) => SchematicPoint | null) {
  /// The wire under the pointer and where the pointer sits on it. A wire's
  /// name is drawn there — beside the eye, rather than at the middle of a run
  /// that may be half a sheet away from what is being looked at — and only for
  /// as long as the pointer stays on that wire.
  const [wireNameAtCursor, setWireNameAtCursor] =
    useState<{ key: string; name: string; x: number; y: number } | null>(null);
  /// Follow the pointer along a wire, so its name can be drawn where the
  /// pointer is. The same point is written over and over as the pointer moves
  /// within a pixel, so identical values are returned as-is and React skips
  /// the render.
  function trackWireNameAtCursor(line: SchematicNetLine, event: MouseEvent<SVGGElement>) {
    const name = line.name;
    if (!name) return;
    const point = rawCanvasPoint(event);
    if (!point) return;
    setWireNameAtCursor((previous) => (
      previous && previous.key === line.key && previous.x === point.x && previous.y === point.y
        ? previous
        : { key: line.key, name, x: point.x, y: point.y }
    ));
  }

  /// Only the wire being left clears the name: leaving one wire for another
  /// fires this after the new wire's first move, and clearing unconditionally
  /// would drop the name that move just put up.
  function clearWireNameAtCursor(key: string) {
    setWireNameAtCursor((previous) => (previous && previous.key === key ? null : previous));
  }

  return { wireNameAtCursor, trackWireNameAtCursor, clearWireNameAtCursor };
}
