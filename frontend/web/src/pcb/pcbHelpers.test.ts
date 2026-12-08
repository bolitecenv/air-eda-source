import { describe, expect, it } from 'vitest';
import { padTextLayout, shortNetName, trackNameLabels } from './pcbHelpers';

describe('net name labels', () => {
  it('shows a hierarchical net by its last element', () => {
    expect(shortNetName('/power/VBUS')).toBe('VBUS');
    expect(shortNetName('NMI')).toBe('NMI');
  });

  it('stacks the pin over the net, along a tall pad', () => {
    const layout = padTextLayout('2', 'NMI', 3, 14.75);
    expect(layout.rotate).toBe(-90);
    expect(layout.pin!.offset).toBeLessThan(0);
    expect(layout.net!.offset).toBeGreaterThan(0);
    // The net name fits the pad's long side.
    expect(3 * 0.62 * layout.net!.size).toBeLessThanOrEqual(14.75);
  });

  it('writes a track name along it, upright, and none on a short stub', () => {
    const labels = trackNameLabels(100, 0, 0, 0, 2, 'NMI');
    expect(labels).toHaveLength(1);
    expect(labels[0]).toMatchObject({ x: 50, y: 0, angle: 0 });
    expect(trackNameLabels(0, 0, 2, 0, 2, 'NMI')).toEqual([]);
    expect(trackNameLabels(0, 0, 400, 0, 2, 'NMI').length).toBeGreaterThan(1);
  });
});
