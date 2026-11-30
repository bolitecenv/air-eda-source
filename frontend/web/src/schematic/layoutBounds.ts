import type { SchematicPoint } from './types';
import { rotatePointAround } from './symbolGraphics';
import type { ObstacleBox } from './netRouting';

type LayoutFrame = {
  width: number;
  height: number;
  cx: number;
  cy: number;
};

export function layoutBoundsAt(
  origin: SchematicPoint,
  layout: LayoutFrame,
  rotation: number,
): ObstacleBox {
  const corners = [
    { x: 0, y: 0 },
    { x: layout.width, y: 0 },
    { x: layout.width, y: layout.height },
    { x: 0, y: layout.height },
  ].map((corner) => {
    const rotated = rotatePointAround(corner.x, corner.y, layout.cx, layout.cy, rotation);
    return {
      x: origin.x + rotated.x,
      y: origin.y + rotated.y,
    };
  });

  return {
    left: Math.min(...corners.map((corner) => corner.x)),
    right: Math.max(...corners.map((corner) => corner.x)),
    top: Math.min(...corners.map((corner) => corner.y)),
    bottom: Math.max(...corners.map((corner) => corner.y)),
  };
}