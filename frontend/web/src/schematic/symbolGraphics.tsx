import { Fragment } from 'react';
import type { SheetSymbol } from './useSchematicSheet';

export type SymbolPrimitive =
  | { kind: 'rectangle'; x1: number; y1: number; x2: number; y2: number }
  | { kind: 'polyline'; points: Array<[number, number]> }
  | { kind: 'circle'; cx: number; cy: number; r: number }
  | { kind: 'arc'; x1: number; y1: number; xm: number; ym: number; x2: number; y2: number };

export type SymbolPin = {
  x: number;
  y: number;
  angle: number;
  length: number;
  number: string;
  name?: string | null;
  pin_type?: string | null;
};

export type SymbolUnit = {
  unit: number;
  label?: string | null;
  primitives: SymbolPrimitive[];
  pins: SymbolPin[];
};

export type SymbolGraphic = {
  /// The library id the symbol was loaded under ("power_gnd").
  name: string;
  /// The name the symbol carries in its own library ("GND", "+3V3"). The id is
  /// a slug and cannot be turned back into this — "+3V3" slugs to "3v3" — so a
  /// power port's rail name has to come from here.
  symbol_name?: string | null;
  reference?: string | null;
  footprint?: string | null;
  /// The part number of a library component, when it names one.
  mpn?: string | null;
  primitives: SymbolPrimitive[];
  pins: SymbolPin[];
  units?: SymbolUnit[];
};

const STROKE = '#1b2940';

function normalizePinName(name: string | null | undefined): string | null {
  const trimmed = (name ?? '').trim();
  if (!trimmed || trimmed === '~') {
    return null;
  }
  return trimmed;
}

type Point = [number, number];

function sampleArc(start: Point, mid: Point, end: Point): Point[] | null {
  const [ax, ay] = start;
  const [bx, by] = mid;
  const [cx, cy] = end;
  const d = 2 * (ax * (by - cy) + bx * (cy - ay) + cx * (ay - by));
  if (Math.abs(d) < 1e-6) {
    return null;
  }

  const ux =
    ((ax * ax + ay * ay) * (by - cy) +
      (bx * bx + by * by) * (cy - ay) +
      (cx * cx + cy * cy) * (ay - by)) /
    d;
  const uy =
    ((ax * ax + ay * ay) * (cx - bx) +
      (bx * bx + by * by) * (ax - cx) +
      (cx * cx + cy * cy) * (bx - ax)) /
    d;
  const radius = Math.hypot(ax - ux, ay - uy);

  const norm = (angle: number): number => {
    let value = angle;
    while (value < 0) value += 2 * Math.PI;
    while (value >= 2 * Math.PI) value -= 2 * Math.PI;
    return value;
  };

  const a0 = Math.atan2(ay - uy, ax - ux);
  const am = Math.atan2(by - uy, bx - ux);
  const a1 = Math.atan2(cy - uy, cx - ux);
  const deltaMid = norm(am - a0);
  const deltaEnd = norm(a1 - a0);
  const sweep = deltaMid <= deltaEnd ? deltaEnd : -(2 * Math.PI - deltaEnd);

  const steps = 18;
  const points: Point[] = [];
  for (let index = 0; index <= steps; index += 1) {
    const angle = a0 + sweep * (index / steps);
    points.push([ux + radius * Math.cos(angle), uy + radius * Math.sin(angle)]);
  }
  return points;
}

// --- Power ports (GND / VCC / VDD / +3V3 …) ---

/** True when a symbol is a built-in power port (single power pin, #PWR ref). */
export function isPowerGraphic(graphic: SymbolGraphic | null | undefined): boolean {
  if (!graphic) {
    return false;
  }
  const reference = (graphic.reference ?? '').trim().toUpperCase();
  return (
    reference.startsWith('#PWR')
    || reference.startsWith('#FLG')
    || (graphic.symbol_name ?? '').startsWith('power:')
    || graphic.name.startsWith('power:')
  );
}

/**
 * The global net a power port drives. Its pin name when it has one, else the
 * symbol's own library name — never the id, which is a slug: a GND port used
 * to tie its pin to a net called "power_gnd", while the backend called the
 * same net "GND" and the two never met.
 */
export function powerNetName(graphic: SymbolGraphic): string {
  const pinName = normalizePinName(graphic.pins[0]?.name);
  if (pinName) {
    return pinName;
  }
  const named = (graphic.symbol_name ?? '').trim() || graphic.name;
  return named.includes(':') ? named.split(':').slice(1).join(':') : named;
}

/// The same names the sheet rules count as grounds (`arrange::is_rail_net`).
/// Testing only for a "GND" prefix drew PGND, AGND and VSSA — three ports the
/// library has — with the supply bar, so a ground read as a rail.
const GROUND_RAILS = ['GND', 'PGND', 'AGND', 'DGND', 'VSS', 'EARTH'];

function isGroundNet(net: string): boolean {
  const upper = net.trim().toUpperCase();
  return GROUND_RAILS.some((rail) => upper.startsWith(rail));
}

/**
 * Draw a power port: the ground/supply glyph and the net label hang off its
 * one pin, KiCad-style. The pin point comes from the cell the backend
 * resolved — the same point a wire attaches to — so the glyph cannot drift off
 * the connection it stands for.
 */
export function renderPowerSymbol(graphic: SymbolGraphic, layout: SheetSymbol): JSX.Element {
  const net = powerNetName(graphic);
  const ground = isGroundNet(net);
  const pin = layout.pins[0];
  const px = pin?.x ?? layout.cx;
  const py = pin?.y ?? layout.cy;

  const glyph: JSX.Element[] = [];
  if (ground) {
    // Short lead down into three shrinking horizontal bars.
    glyph.push(<line key="lead" x1={px} y1={py} x2={px} y2={py + 12} stroke={STROKE} strokeWidth={2} />);
    const bars: Array<[number, number]> = [
      [py + 12, 16],
      [py + 16, 10],
      [py + 20, 5],
    ];
    bars.forEach(([y, half], index) => {
      glyph.push(
        <line key={`bar-${index}`} x1={px - half} y1={y} x2={px + half} y2={y} stroke={STROKE} strokeWidth={2} />,
      );
    });
  } else {
    // Short lead up into a supply bar.
    glyph.push(<line key="lead" x1={px} y1={py} x2={px} y2={py - 12} stroke={STROKE} strokeWidth={2} />);
    glyph.push(
      <line key="bar" x1={px - 12} y1={py - 12} x2={px + 12} y2={py - 12} stroke={STROKE} strokeWidth={2} />,
    );
  }

  return (
    <g>
      {glyph}
      <text
        x={px}
        y={ground ? py + 34 : py - 18}
        textAnchor="middle"
        style={{ fill: STROKE, fontSize: 13, fontWeight: 700 }}
      >
        {net}
      </text>
    </g>
  );
}

// --- Per-component symbol drawing ---

// The cell a symbol is drawn in is resolved by the backend's layout.rs
// (`symbol_layout`), which decides the scale and snaps the pins; the editor
// only draws the shapes the backend already placed. One path for every part,
// whether it has two pins or a hundred.

/// A pin as this file draws it: the stub from the body out to the wire point.
type DrawnPin = {
  number: string;
  name?: string | null;
  x: number;
  y: number;
  innerX: number;
  innerY: number;
};

/// Cell geometry — size, rotation centre, pin points — is resolved by the
/// backend (`/schematic/sheet`) and read through `useSchematicSheet`. What
/// stays here is drawing: turning a symbol's primitives into the shapes inside
/// that cell.

export function rotatePointAround(
  x: number,
  y: number,
  cx: number,
  cy: number,
  angleDeg: number,
): { x: number; y: number } {
  const angle = (angleDeg * Math.PI) / 180;
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const dx = x - cx;
  const dy = y - cy;
  return { x: cx + dx * cos - dy * sin, y: cy + dx * sin + dy * cos };
}

/** Split a symbol ref like "Lib:Name#2" into its base key and unit number. */
export function parseSymbolRef(ref: string): { base: string; unit: number | null } {
  const hashIndex = ref.lastIndexOf('#');
  if (hashIndex > 0) {
    const unit = Number(ref.slice(hashIndex + 1));
    return { base: ref.slice(0, hashIndex), unit: Number.isFinite(unit) ? unit : null };
  }
  return { base: ref, unit: null };
}

function selectUnit(graphic: SymbolGraphic, unit: number | null): SymbolGraphic {
  const units = graphic.units;
  if (!units || units.length === 0) {
    return graphic;
  }
  if (unit == null) {
    return graphic;
  }
  const found = units.find((candidate) => candidate.unit === unit);
  if (!found) {
    return graphic;
  }
  return {
    name: `${graphic.name}#${unit}`,
    primitives: found.primitives,
    pins: found.pins,
    units,
  };
}

export function resolveComponentGraphic(
  graphics: Record<string, SymbolGraphic>,
  component: { refdes: string; symbol_ref?: string | null },
): SymbolGraphic | null {
  const explicit = component.symbol_ref?.trim();
  if (explicit) {
    const { base, unit } = parseSymbolRef(explicit);
    // Project-owned state: a symbol with the same ID in another project may differ.
    const graphic = graphics[base] ?? graphics[explicit];
    if (graphic) {
      return selectUnit(graphic, unit);
    }
  }
  // No symbol_ref, or the library has no graphic for it: report that rather
  // than guessing one from the refdes — "R1" is not evidence that the part is
  // whatever happens to be filed under "R".
  return null;
}

/// The outline of a symbol that is not on the sheet yet — what a part being
/// carried on the cursor looks like before it is dropped.
///
/// This draws the library's own primitives, not the backend's laid-out cell:
/// there is no cell until the part is placed. It is scaled to fit a fixed box
/// through a nested viewBox rather than by re-deriving the backend's transform,
/// so it stays a recognisable outline (a resistor's body, a capacitor's plates)
/// without pretending to be the final geometry.
export function renderSymbolGhost(
  graphic: SymbolGraphic | null,
  cx: number,
  cy: number,
  size: number,
): JSX.Element | null {
  const primitives = (graphic?.primitives ?? []).map(primitive => {
    if (primitive.kind !== 'arc') return primitive;
    const start: Point = [primitive.x1, primitive.y1];
    const mid: Point = [primitive.xm, primitive.ym];
    const end: Point = [primitive.x2, primitive.y2];
    return { kind: 'polyline' as const, points: sampleArc(start, mid, end) ?? [start, mid, end] };
  });
  // Symbol records use KiCad coordinates: the pin starts at the connection
  // point and its angle points into the symbol, before the SVG Y-axis flip.
  const leads = (graphic?.pins ?? []).map(pin => {
    const radians = pin.angle * Math.PI / 180;
    return {
      x1: pin.x, y1: pin.y,
      x2: pin.x + pin.length * Math.cos(radians),
      y2: pin.y + pin.length * Math.sin(radians),
    };
  });
  if (!primitives.length && !leads.length) return null;

  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  const include = (x: number, y: number) => {
    minX = Math.min(minX, x);
    minY = Math.min(minY, y);
    maxX = Math.max(maxX, x);
    maxY = Math.max(maxY, y);
  };
  for (const primitive of primitives) {
    if (primitive.kind === 'rectangle') {
      include(primitive.x1, primitive.y1);
      include(primitive.x2, primitive.y2);
    } else if (primitive.kind === 'polyline') {
      for (const [x, y] of primitive.points) include(x, y);
    } else {
      include(primitive.cx - primitive.r, primitive.cy - primitive.r);
      include(primitive.cx + primitive.r, primitive.cy + primitive.r);
    }
  }
  for (const lead of leads) {
    include(lead.x1, lead.y1);
    include(lead.x2, lead.y2);
  }
  if (!Number.isFinite(minX) || !Number.isFinite(minY)) {
    return null;
  }

  // Many library parts carry no body of their own — a 2-pin passive is two
  // leads, and the backend derives the box between them when it lays the cell
  // out. The ghost has no cell to ask, so it draws that box itself; without it
  // half the library would be carried around as an empty pair of stubs.
  //
  // The box is sized from the longer span, not from each axis: a part whose
  // pins run straight up and down has no width at all to scale against.
  let body: { x: number; y: number; width: number; height: number } | null = null;
  if (!primitives.length && leads.length) {
    const span = Math.max(maxX - minX, maxY - minY, 0.1);
    const midX = (minX + maxX) / 2;
    const midY = (minY + maxY) / 2;
    const halfW = Math.max((maxX - minX) * 0.3, span * 0.16);
    const halfH = Math.max((maxY - minY) * 0.3, span * 0.16);
    body = { x: midX - halfW, y: midY - halfH, width: halfW * 2, height: halfH * 2 };
    include(body.x, body.y);
    include(body.x + body.width, body.y + body.height);
  }

  const width = Math.max(maxX - minX, 0.1);
  const height = Math.max(maxY - minY, 0.1);
  // The library draws with y up; the sheet draws with y down.
  const flip = `matrix(1 0 0 -1 0 ${minY + maxY})`;
  const lineWidth = Math.max(width, height) / 30;

  return (
    <svg
      x={cx - size / 2}
      y={cy - size / 2}
      width={size}
      height={size}
      viewBox={`${minX} ${minY} ${width} ${height}`}
      preserveAspectRatio="xMidYMid meet"
      overflow="visible"
    >
      <g transform={flip}>
        {body ? (
          <rect
            x={body.x}
            y={body.y}
            width={body.width}
            height={body.height}
            fill="none"
            stroke="currentColor"
            strokeWidth={lineWidth}
          />
        ) : null}
        {leads.map((lead, index) => (
          <line key={`pin-${index}`} {...lead} stroke="currentColor" strokeWidth={lineWidth} />
        ))}
        {primitives.map((primitive, index) => {
          const stroke = { fill: 'none', stroke: 'currentColor', strokeWidth: lineWidth };
          if (primitive.kind === 'rectangle') {
            return (
              <rect
                key={index}
                x={Math.min(primitive.x1, primitive.x2)}
                y={Math.min(primitive.y1, primitive.y2)}
                width={Math.abs(primitive.x2 - primitive.x1)}
                height={Math.abs(primitive.y2 - primitive.y1)}
                {...stroke}
              />
            );
          }
          if (primitive.kind === 'polyline') {
            return <polyline key={index} points={primitive.points.map(([x, y]) => `${x},${y}`).join(' ')} {...stroke} />;
          }
          return <circle key={index} cx={primitive.cx} cy={primitive.cy} r={primitive.r} {...stroke} />;
        })}
      </g>
    </svg>
  );
}

export function renderMultiPinSymbol(graphic: SymbolGraphic, layout: SheetSymbol, symbolRotation = 0): JSX.Element | null {
  if (!graphic || graphic.pins.length < 1) {
    return null;
  }

  // The backend already scaled the primitives and pins into this cell, so the
  // editor draws them here rather than re-deriving the transform.
  const pins: DrawnPin[] = layout.pins.map((pin) => ({
    number: pin.number,
    name: pin.name,
    x: pin.x,
    y: pin.y,
    innerX: pin.inner_x,
    innerY: pin.inner_y,
  }));
  const format = (point: { x: number; y: number }): string => `${point.x.toFixed(2)},${point.y.toFixed(2)}`;

  const elements: JSX.Element[] = [];
  layout.primitives.forEach((primitive, index) => {
    if (primitive.kind === 'rectangle') {
      const corners = [
        { x: primitive.x1, y: primitive.y1 },
        { x: primitive.x2, y: primitive.y1 },
        { x: primitive.x2, y: primitive.y2 },
        { x: primitive.x1, y: primitive.y2 },
      ];
      elements.push(
        <polygon key={`prim-${index}`} points={corners.map(format).join(' ')} fill="none" stroke={STROKE} strokeWidth={1.6} />,
      );
    } else if (primitive.kind === 'polyline') {
      elements.push(
        <polyline key={`prim-${index}`} points={primitive.points.map(([x, y]) => `${x.toFixed(2)},${y.toFixed(2)}`).join(' ')} fill="none" stroke={STROKE} strokeWidth={1.6} />,
      );
    } else if (primitive.kind === 'circle') {
      elements.push(
        <circle key={`prim-${index}`} cx={primitive.cx.toFixed(2)} cy={primitive.cy.toFixed(2)} r={primitive.r.toFixed(2)} fill="none" stroke={STROKE} strokeWidth={1.6} />,
      );
    } else if (primitive.kind === 'arc') {
      const sampled = sampleArc([primitive.x1, primitive.y1], [primitive.xm, primitive.ym], [primitive.x2, primitive.y2]);
      const pts = (sampled ?? [[primitive.x1, primitive.y1], [primitive.x2, primitive.y2]]).map(([x, y]) => ({ x, y }));
      elements.push(
        <polyline key={`prim-${index}`} points={pts.map(format).join(' ')} fill="none" stroke={STROKE} strokeWidth={1.6} />,
      );
    }
  });

  // A symbol with no body of its own is given one by the backend, derived from
  // where its own leads end. Nothing is drawn here to stand in for a missing
  // shape: the box this used to fall back to spanned the whole cell, which put
  // every pin inside the body it was supposed to attach to.

  return (
    <g>
      {pins.map((pin) => (
        <line
          key={`stub-${pin.number}`}
          x1={pin.x.toFixed(2)}
          y1={pin.y.toFixed(2)}
          x2={pin.innerX.toFixed(2)}
          y2={pin.innerY.toFixed(2)}
          stroke={STROKE}
          strokeWidth={1.6}
        />
      ))}
      {elements.map((element, index) => (
        <Fragment key={index}>{element}</Fragment>
      ))}
      {pins.map((pin) => {
        const dx = pin.x - pin.innerX;
        const dy = pin.y - pin.innerY;
        const mostlyVertical = Math.abs(dy) > Math.abs(dx);
        const flipped = ((symbolRotation % 360) + 360) % 360 === 180;
        if (!mostlyVertical) {
          const px = pin.innerX + dx * 0.25;
          const py = pin.innerY + dy * 0.25 - 2;
          return (
            <text
              key={`pinlabel-${pin.number}`}
              x={px.toFixed(2)}
              y={py.toFixed(2)}
              transform={flipped ? `rotate(180 ${px.toFixed(2)} ${py.toFixed(2)})` : undefined}
              textAnchor="middle"
              dominantBaseline={flipped ? 'hanging' : undefined}
              className="comp-pin-number"
            >
              {pin.number}
            </text>
          );
        }
        // Turned along the pin, like its name. Left flat, a number on a top or
        // bottom pin runs into the names of the pins down the sides, which
        // occupy the same band of the sheet.
        const baseRot = dy < 0 ? 90 : -90;
        const textRot = flipped ? baseRot + 180 : baseRot;
        const anchorX = (pin.x + pin.innerX) / 2 - 4;
        const anchorY = (pin.y + pin.innerY) / 2;
        return (
          <text
            key={`pinlabel-${pin.number}`}
            x={anchorX.toFixed(2)}
            y={anchorY.toFixed(2)}
            transform={`rotate(${textRot} ${anchorX.toFixed(2)} ${anchorY.toFixed(2)})`}
            textAnchor="middle"
            dominantBaseline="middle"
            className="comp-pin-number"
          >
            {pin.number}
          </text>
        );
      })}
      {pins.map((pin) => {
        const pinName = normalizePinName(pin.name);
        if (!pinName) {
          return null;
        }
        // A passive's pins are named "~" in the library, which normalizes to
        // nothing above — so the parts with no room to write in are already
        // the parts with nothing to write, and a name that is there ("+", "IN-")
        // is there because it tells the reader which end is which.
        const vx = pin.innerX - pin.x;
        const vy = pin.innerY - pin.y;
        const length = Math.hypot(vx, vy) || 1;
        const nx = vx / length;
        const ny = vy / length;
        const labelX = pin.innerX + nx * 8;
        const labelY = pin.innerY + ny * 8;
        const mostlyHorizontal = Math.abs(nx) >= Math.abs(ny);
        const flipped = ((symbolRotation % 360) + 360) % 360 === 180;
        if (mostlyHorizontal) {
          // Centred on the pin line rather than floating above it, so it stays
          // clear of whatever the pins on the adjacent edge put in that band.
          const anchor = flipped ? (nx > 0 ? 'end' : 'start') : (nx > 0 ? 'start' : 'end');
          return (
            <text
              key={`pinname-${pin.number}`}
              x={labelX.toFixed(2)}
              y={labelY.toFixed(2)}
              transform={flipped ? `rotate(180 ${labelX.toFixed(2)} ${labelY.toFixed(2)})` : undefined}
              textAnchor={anchor}
              dominantBaseline="middle"
              className="comp-pin-name"
            >
              {pinName}
            </text>
          );
        }
        // A pin on the top or bottom edge gets its name set along the pin, the
        // way KiCad does. Laid out horizontally it would run straight through
        // its neighbours' names, which are only one 20px grid step away.
        const baseRot = ny > 0 ? 90 : -90;
        const textRot = flipped ? baseRot + 180 : baseRot;
        return (
          <text
            key={`pinname-${pin.number}`}
            x={labelX.toFixed(2)}
            y={labelY.toFixed(2)}
            transform={`rotate(${textRot} ${labelX.toFixed(2)} ${labelY.toFixed(2)})`}
            textAnchor={flipped ? 'end' : 'start'}
            dominantBaseline="middle"
            className="comp-pin-name"
          >
            {pinName}
          </text>
        );
      })}
    </g>
  );
}
