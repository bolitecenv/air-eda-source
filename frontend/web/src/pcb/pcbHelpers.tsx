export function niceStep(value: number): number {
  if (!Number.isFinite(value) || value <= 0) {
    return 1;
  }
  const exponent = Math.floor(Math.log10(value));
  const base = Math.pow(10, exponent);
  const candidates = [1, 2, 5, 10].map((factor) => factor * base);
  let closest = candidates[0];
  for (const candidate of candidates) {
    if (Math.abs(candidate - value) < Math.abs(closest - value)) {
      closest = candidate;
    }
  }
  return closest;
}

export function adaptiveGridStep(baseGridStep: number, zoom: number): number {
  const zoomSafe = Math.max(0.01, zoom);
  const ideal = baseGridStep / zoomSafe;
  const minStep = baseGridStep / 40;
  const maxStep = baseGridStep * 10;
  return Math.max(minStep, Math.min(maxStep, niceStep(ideal)));
}

export function padPinLabelFontSize(pin: string, padW: number, padH: number): number {
  const label = (pin || '').trim();
  const charCount = Math.max(1, label.length);
  const minDim = Math.max(1, Math.min(padW, padH));
  const heightLimit = minDim * 0.62;
  const widthLimit = (minDim * 0.78) / (charCount * 0.62);
  return Math.max(1.8, Math.min(10, heightLimit, widthLimit));
}

export type RenderPad = {
  pin: string;
  x: number;
  y: number;
  w: number;
  h: number;
  round: boolean;
  shape?: string;
  angle?: number;
  roundrectRatio?: number;
  platedThrough?: boolean;
  holeDiameter?: number;
  holeShape?: string;
  holeWidth?: number;
  holeHeight?: number;
};

export function resolvePadShape(pad: RenderPad): 'circle' | 'oval' | 'roundrect' | 'rect' | 'right_triangle' {
  const raw = (pad.shape ?? '').trim().toLowerCase();
  if (raw === 'right_triangle' || raw === 'circle' || raw === 'oval' || raw === 'roundrect' || raw === 'rect') {
    return raw;
  }
  if (pad.round) {
    return Math.abs(pad.w - pad.h) < 0.01 ? 'circle' : 'oval';
  }
  return 'rect';
}

export const LAYER_COLOR: Record<string, string> = {
  front_copper: '#f59e0b',
  back_copper: '#60a5fa',
  board_outline: '#22c55e',
  silkscreen: '#f5f5f5',
  // Back-side silk reads as part of the blue back side, as in KiCad.
  silkscreen_back: '#8fb0e8',
  solder_mask: '#22c55e',
  solder_mask_back: '#16a34a',
  parts_name: '#f9fafb',
};

const INNER_LAYER_COLORS = [
  '#f472b6', '#a78bfa', '#34d399', '#fb7185', '#22d3ee', '#fbbf24',
  '#c084fc', '#4ade80', '#f87171', '#38bdf8', '#e879f9', '#bef264',
  '#fb923c', '#2dd4bf', '#a3e635', '#facc15', '#67e8f9', '#f0abfc',
];

/// A footprint mounted on the bottom of the board. Flipping a part sets
/// `flipped`; a board imported with the part already underneath may say so
/// with its layer instead.
export function isBackSidePart(part: { layer?: string; flipped?: boolean }): boolean {
  return (part.flipped ?? false) || part.layer === 'back';
}

export function layerColor(layer: string): string {
  const fixed = LAYER_COLOR[layer];
  if (fixed) {
    return fixed;
  }
  const innerMatch = /^in(\d+)_copper$/.exec(layer);
  if (innerMatch) {
    const n = Number(innerMatch[1]);
    return INNER_LAYER_COLORS[(n - 1) % INNER_LAYER_COLORS.length] ?? '#94a3b8';
  }
  return '#94a3b8';
}

/// KiCad shows a net by its last path element: `/power/VBUS` reads `VBUS`.
export function shortNetName(net: string): string {
  const parts = net.split('/').filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : net;
}

/// Average advance per character in the canvas face (Roboto Condensed), as a
/// fraction of the font size; caps-heavy net names run near this.
const TEXT_ADVANCE = 0.54;

export type PadTextLayout = {
  /// Upright, or turned to read along a tall pad.
  rotate: number;
  pin: { size: number; offset: number } | null;
  net: { size: number; offset: number } | null;
};

/// Where a pad's number and net name go, KiCad-style: along the pad's long
/// axis, the number over the net name when both are shown. `w`/`h` are the
/// pad as drawn on screen (after the part's rotation). Offsets run across
/// the text, in its own frame.
export function padTextLayout(pin: string | null, net: string | null, w: number, h: number): PadTextLayout {
  const tall = h > w * 1.2;
  const long = tall ? h : w;
  const short = tall ? w : h;
  const fit = (text: string, lineShare: number) =>
    Math.max(0.5, Math.min(10, short * lineShare, (long * 0.86) / (Math.max(1, text.length) * TEXT_ADVANCE)));
  if (pin && net) {
    const pinSize = fit(pin, 0.4);
    const netSize = fit(net, 0.32);
    const gap = (pinSize + netSize) * 0.5;
    return { rotate: tall ? -90 : 0, pin: { size: pinSize, offset: -gap * 0.55 }, net: { size: netSize, offset: gap * 0.55 } };
  }
  if (pin) return { rotate: tall ? -90 : 0, pin: { size: padPinLabelFontSize(pin, w, h), offset: 0 }, net: null };
  if (net) return { rotate: tall ? -90 : 0, pin: null, net: { size: fit(net, 0.55), offset: 0 } };
  return { rotate: 0, pin: null, net: null };
}

export type TrackNameLabel = { x: number; y: number; angle: number; size: number };

/// KiCad writes a track's net name inside its copper, along it, repeated on
/// a long run; a segment too short to hold the text gets none.
export function trackNameLabels(
  x1: number, y1: number, x2: number, y2: number, width: number, name: string,
): TrackNameLabel[] {
  const length = Math.hypot(x2 - x1, y2 - y1);
  const size = width * 0.72;
  const textLength = name.length * TEXT_ADVANCE * size;
  if (size <= 0 || textLength * 1.3 > length) return [];
  let angle = (Math.atan2(y2 - y1, x2 - x1) * 180) / Math.PI;
  // Keep it readable: never upside down.
  if (angle > 90) angle -= 180;
  if (angle <= -90) angle += 180;
  // About one name per 12 mm of run, so a long track still says its net
  // wherever it is in view, without turning into a dotted line of text.
  const count = Math.max(1, Math.floor(length / Math.max(120, textLength * 6)));
  return Array.from({ length: count }, (_, index) => {
    const t = (index + 0.5) / count;
    return { x: x1 + (x2 - x1) * t, y: y1 + (y2 - y1) * t, angle, size };
  });
}
