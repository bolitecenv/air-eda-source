export function snapToGrid(value: number, gridSize: number): number {
  if (gridSize <= 1) {
    return value;
  }
  return Math.round(value / gridSize) * gridSize;
}

/// Where a screen position falls in an SVG's own coordinates.
///
/// Asks the element for its transform rather than scaling the pointer by the
/// bounding rectangle. A `viewBox` is letterboxed by default
/// (`preserveAspectRatio="xMidYMid meet"`), so whenever the element and the
/// viewBox disagree on aspect ratio there is padding on one axis that the
/// rectangle knows nothing about — mapping through it puts the point tens of
/// units away from the cursor on that axis. That is invisible for a drag, where
/// the same error cancels between grab and move, and plainly wrong for anything
/// placed where the pointer is.
export function svgPointAt(
  svg: SVGSVGElement | null,
  clientX: number,
  clientY: number,
): { x: number; y: number } | null {
  if (!svg) {
    return null;
  }
  const screenToSvg = svg.getScreenCTM()?.inverse();
  if (!screenToSvg) {
    return null;
  }
  const point = svg.createSVGPoint();
  point.x = clientX;
  point.y = clientY;
  const mapped = point.matrixTransform(screenToSvg);
  return { x: mapped.x, y: mapped.y };
}
