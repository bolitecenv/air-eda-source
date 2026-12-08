import { describe, expect, it } from 'vitest';
import { fieldPeak, readEz } from './TwoPortResult';

describe('two-port field plane', () => {
  const plane = {x_mm:[2,3,7], y_mm:[5,10], depth_mm:0.8};
  it('uses physical coordinates on the nonuniform mesh and bounds the probe to the grid', () => {
    expect(readEz(plane,[1,2,3,4,5,6],4.8,9)).toBe(5);
    expect(readEz(plane,[1,2,3,4,5,6],5.2,5)).toBe(3);
    expect(readEz(plane,[1,2,3,4,5,6],1.9,5)).toBeNull();
  });
  it('keeps the color scale fixed when switching frequency', () => {
    expect(fieldPeak([{frequency_mhz:500,s11_db:-30,ez_rms_v_m:[2,7]}, {frequency_mhz:2000,s11_db:-1,ez_rms_v_m:[4,1]}])).toBe(7);
  });
});
