export type OutlinePoint = [number, number];
export type OutlineCorner = { kind: 'sharp' } | { kind: 'chamfer' | 'fillet'; size: number };
export type OutlineVertex = { point: OutlinePoint; corner: OutlineCorner };
export type BoardOutline =
  | { kind: 'circle'; center: OutlinePoint; radius: number }
  | { kind: 'polygon'; vertices: OutlineVertex[] };
export type OutlineEdge =
  | { kind: 'line'; start: OutlinePoint; end: OutlinePoint }
  | { kind: 'arc'; start: OutlinePoint; end: OutlinePoint; center: OutlinePoint; clockwise: boolean };
export type OutlineGeometry = {
  outline: BoardOutline;
  path: string;
  edges: OutlineEdge[];
  polygon: OutlinePoint[];
  bounds: [number, number, number, number];
  chord_error: number;
};

export function rectangleOutline(
  x = 100, y = 100, width = 800, height = 700, corners: OutlineCorner[] = [],
): BoardOutline {
  return {
    kind: 'polygon',
    vertices: ([[x, y], [x + width, y], [x + width, y + height], [x, y + height]] as OutlinePoint[])
      .map((point, i) => ({ point, corner: corners[i] ?? { kind: 'sharp' } })),
  };
}

export function outlineRectangle(outline: BoardOutline): [number, number, number, number] | null {
  if (outline.kind !== 'polygon' || outline.vertices.length !== 4) return null;
  const [a, b, c, d] = outline.vertices.map(v => v.point);
  return a[1] === b[1] && b[0] === c[0] && c[1] === d[1] && d[0] === a[0] && b[0] > a[0] && d[1] > a[1]
    ? [a[0], a[1], b[0] - a[0], d[1] - a[1]] : null;
}
