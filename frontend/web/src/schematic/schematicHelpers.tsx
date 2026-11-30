import type { RoutePoint } from './useCanvasInteraction';
import type { ModulePortDto } from './types';

export function renderUnresolvedSymbol() {
  return (
    <g>
      <rect
        x="20"
        y="4"
        width="80"
        height="32"
        rx="4"
        fill="none"
        stroke="#94a3b8"
        strokeWidth="1.5"
        strokeDasharray="4 3"
      />
      <text x="60" y="24" textAnchor="middle" fontSize="11" fill="#94a3b8">
        シンボル未取得
      </text>
    </g>
  );
}

/// Label under a symbol: the library reference it was drawn from. No guessing
/// from the refdes — an unmapped component says so.
/// The small third line under a part: which symbol it is drawn with, when that
/// says something Ref and Value do not. A component-library symbol is filed
/// under a slug of its footprint name ("r_0603_1608metric_pad0_98x0_95mm_handsolder"),
/// which is an id rather than a name, so it gets no line; a KiCad
/// "Library:Name" symbol shows its name unless the Value already says it.
export function componentTypeLabel(component: { symbol_ref?: string | null; value?: string }): string | null {
  const ref = component.symbol_ref?.trim();
  if (!ref) {
    return 'シンボル未割当';
  }
  if (!ref.includes(':')) {
    return null;
  }
  const name = ref.split(':').pop() ?? ref;
  return name === component.value?.trim() ? null : name;
}

export function normalizeRotation(value: number): number {
  return ((value % 360) + 360) % 360;
}

export function toPath(points: RoutePoint[]): string {
  return points.map((point, index) => `${index === 0 ? 'M' : 'L'} ${point.x} ${point.y}`).join(' ');
}

export function truncateLabel(value: string, limit: number): string {
  return value.length > limit ? `${value.slice(0, Math.max(1, limit - 1))}…` : value;
}

export function movableLabelHitBox(x: number, y: number, text: string, anchor: 'start' | 'end' = 'start') {
  const width = Math.max(64, text.length * 8 + 20);
  return {
    x: anchor === 'end' ? x - width + 10 : x - 10,
    y: y - 22,
    width,
    height: 36,
  };
}

/// Rough box around a note written on the sheet, so it can be picked up.
/// Measuring the glyphs would mean reading back a rendered node; the drawing
/// only needs a target big enough to grab and tight enough not to swallow
/// whatever is beside it. The 0.55 is an average advance width for the sheet's
/// sans face — near enough at any size that the box still covers the text.
export function annotationTextBox(
  x: number,
  y: number,
  lines: string[],
  lineHeight: number,
  fontSize: number,
) {
  const longest = lines.reduce((max, line) => Math.max(max, line.length), 0);
  return {
    x: x - 6,
    y: y - lineHeight + 2,
    width: Math.max(40, longest * fontSize * 0.55 + 12),
    height: lineHeight * Math.max(1, lines.length) + 6,
  };
}

/// The id a new module port takes from the name it was given.
///
/// Derived rather than generated because the canvas has to file the terminal's
/// placement under `module-port:<id>` at the moment it is dropped — before the
/// changeset that creates the port has been sent, let alone answered. A name
/// with nothing an id can be built from (all-Japanese, say) still has to reach
/// the same id from both sides, so the fallback hashes the name instead of
/// reaching for the clock.
export function sanitizeModulePortId(name: string): string {
  const stripped = name.replace(/[^A-Za-z0-9_-]/g, '').replace(/^[^A-Za-z]+/, '');
  if (stripped) {
    return stripped;
  }
  let hash = 0;
  for (let index = 0; index < name.length; index += 1) {
    hash = (Math.imul(hash, 31) + name.charCodeAt(index)) >>> 0;
  }
  return `port-${hash.toString(36)}`;
}

export function modulePortMarkerPath(
  x: number,
  y: number,
  side: 'left' | 'right',
  direction: ModulePortDto['direction'],
) {
  if (direction === 'bidirectional' || direction === 'passive') {
    return `M ${x} ${y - 5} L ${x + 5} ${y} L ${x} ${y + 5} L ${x - 5} ${y} Z`;
  }
  const pointsRight = direction === 'output' || direction === 'power_out'
    ? side === 'right'
    : side === 'left';
  return pointsRight
    ? `M ${x + 6} ${y} L ${x - 4} ${y - 5} L ${x - 4} ${y + 5} Z`
    : `M ${x - 6} ${y} L ${x + 4} ${y - 5} L ${x + 4} ${y + 5} Z`;
}
