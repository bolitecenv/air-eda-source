import { isNonPlatedHole, type FootprintPad } from '../footprints';

// A KiCad land can be composed of overlapping primitives with the same pin.
// Keep every copper primitive and drill, but label a land only once.
function containsPadCenter(land: FootprintPad, pad: FootprintPad) {
  const dx = pad.x + pad.w / 2 - land.x - land.w / 2;
  const dy = pad.y + pad.h / 2 - land.y - land.h / 2;
  const rad = (land.angle ?? 0) * Math.PI / 180;
  const x = Math.abs(dx * Math.cos(rad) + dy * Math.sin(rad));
  const y = Math.abs(dy * Math.cos(rad) - dx * Math.sin(rad));
  const w = land.w / 2, h = land.h / 2;
  if (x > w || y > h) return false;
  if (land.shape === 'right_triangle') return dx === 0 && dy === 0;
  const r = land.shape === 'roundrect' ? Math.min(w, h) * 2 * (land.roundrectRatio ?? 0.25)
    : land.round || land.shape === 'oval' || land.shape === 'circle' ? Math.min(w, h) : 0;
  return !r || Math.hypot(Math.max(0, x - w + r), Math.max(0, y - h + r)) <= r;
}

function thermalLabelPosition(anchor: FootprintPad, drills: FootprintPad[]) {
  const angle = (anchor.angle ?? 0) * Math.PI / 180;
  const cx = anchor.x + anchor.w / 2, cy = anchor.y + anchor.h / 2;
  let best = { x: cx, y: cy, size: 0 };
  for (const [fx, fy] of [[0, 0], [0, -0.25], [0, 0.25], [-0.25, 0], [0.25, 0]]) {
    const dx = anchor.w * fx, dy = anchor.h * fy;
    const x = cx + dx * Math.cos(angle) - dy * Math.sin(angle);
    const y = cy + dx * Math.sin(angle) + dy * Math.cos(angle);
    let radius = Math.min(anchor.w / 2 - Math.abs(dx), anchor.h / 2 - Math.abs(dy));
    for (const hole of drills) {
      const r = Math.max(hole.holeWidth ?? 0, hole.holeHeight ?? 0, hole.holeDiameter ?? 0) / 2;
      radius = Math.min(radius, Math.hypot(x - hole.x - hole.w / 2, y - hole.y - hole.h / 2) - r);
    }
    if (radius > best.size) best = { x, y, size: radius };
  }
  return best;
}

export function footprintPadArtwork(pads: FootprintPad[], partBack: boolean, frontVisible: boolean, backVisible: boolean, backOnTop: boolean) {
  const copper = pads.filter(pad => !isNonPlatedHole(pad) && (pad.platedThrough
    ? frontVisible || backVisible : (partBack !== Boolean(pad.oppositeSide) ? backVisible : frontVisible)));
  const back = (pad: FootprintPad) => partBack !== Boolean(pad.oppositeSide);
  const order = (pad: FootprintPad) => pad.platedThrough ? 2 : Number(back(pad) === backOnTop);
  copper.sort((a, b) => order(a) - order(b));
  const byPin = new Map<string, FootprintPad[]>();
  for (const pad of copper) {
    const pin = String(pad.pin ?? '').trim();
    if (!pin) continue;
    const group = byPin.get(pin);
    if (group) group.push(pad);
    else byPin.set(pin, [pad]);
  }
  const compound = new Set<FootprintPad>();
  const labels: FootprintPad[] = [];
  const thermalLabels = new Map<FootprintPad, { x: number; y: number; size: number }>();
  for (const group of byPin.values()) {
    // Prefer a large land over its via or paste-window subpads.
    group.sort((a, b) => (b.w * b.h - a.w * a.h) || order(b) - order(a));
    const anchors: FootprintPad[] = [];
    for (const pad of group) {
      const anchor = anchors.find(other => containsPadCenter(other, pad));
      if (anchor) {
        compound.add(anchor);
        compound.add(pad);
      } else anchors.push(pad);
    }
    for (const anchor of anchors) {
      const drills = group.filter(pad => pad.platedThrough && containsPadCenter(anchor, pad));
      if (!anchor.platedThrough && drills.length) {
        // Fit an upright label in copper between the drills. The middle of an
        // exposed pad is frequently itself drilled.
        const best = thermalLabelPosition(anchor, drills);
        if (best.size <= 0) continue;
        thermalLabels.set(anchor, best);
      }
      labels.push(anchor);
    }
  }
  return { copper, compound, labels, thermalLabels };
}
