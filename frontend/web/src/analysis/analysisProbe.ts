import { type TextLookup, localText } from '../common/catalog';
export type ProbeQuantity = 'temperature_c' | 'loss_w' | 'drop_mv' | 'voltage_v' | 'current_density_a_mm2';
export type ProbeCell = { contours: number[][][]; floating?: boolean; ideal_contact?: boolean } & Partial<Record<ProbeQuantity, number | null>>;

/** Sample the solver cell containing the point, using the same even-odd rule
 * as the rendered paths. Never substitute a nearby cell across a hole/gap. */
export function createAnalysisSampler(cells: ProbeCell[], quantity: ProbeQuantity) {
  const entries = cells.flatMap(cell => {
    const value = cell[quantity];
    if (cell.floating || (quantity === 'current_density_a_mm2' && cell.ideal_contact) || !Number.isFinite(value)) return [];
    let left = Infinity, right = -Infinity, top = Infinity, bottom = -Infinity;
    for (const ring of cell.contours) for (const [x, y] of ring) {
      left = Math.min(left, x); right = Math.max(right, x);
      top = Math.min(top, y); bottom = Math.max(bottom, y);
    }
    return [{ cell, value: value!, left, right, top, bottom }];
  });
  return (x: number, y: number): number | null => {
    for (const entry of entries) {
      if (x < entry.left || x > entry.right || y < entry.top || y > entry.bottom) continue;
      let inside = false;
      for (const ring of entry.cell.contours) {
        for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
          const [ax, ay] = ring[i], [bx, by] = ring[j];
          if ((ay > y) !== (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax) inside = !inside;
        }
      }
      if (inside) return entry.value;
    }
    return null;
  };
}

/** Far-field directions are angular samples at a fixed observation distance,
 * never a spatial field on the board. Match the renderer's +X to -Y azimuth. */
export function createFarFieldSampler(phi: number[], row: number[], port: { x_mm: number; y_mm: number }, radius: number, text: TextLookup = (key, ...args) => localText('ja', key, ...args)) {
  return (x: number, y: number) => {
    const dx = x - port.x_mm * 10, dy = port.y_mm * 10 - y;
    const distance = Math.hypot(dx, dy);
    if (!phi.length || distance < radius * .025 || distance > radius) return { value: null, detail: text('ui.point_inside_the_radiation_pattern_to_select') };
    const angle = (Math.atan2(dy, dx) * 180 / Math.PI + 360) % 360;
    const delta = (p: number) => Math.abs(((p - angle + 540) % 360) - 180);
    const index = phi.reduce((best, p, i) => delta(p) < delta(phi[best]) ? i : best, 0);
    const value = row[index];
    return { value: Number.isFinite(value) && value >= 0 ? value : null, detail: text('ui.0_nearest_sample', phi[index]) };
  };
}
