import { describe, expect, it } from 'vitest';
import { analysisOverlayIsCurrent, analysisColor, type AnalysisJob } from './PcbThermalAnalysis';
const job: AnalysisJob = { id: 'job', extension: 'thermal-steady-2d5', fingerprint: 'abc', revision: '1', status: 'succeeded', created: 0, stale: false };
describe('analysis overlay validity', () => {
  it('requires a successful current snapshot and an unchanged local design', () => {
    expect(analysisOverlayIsCurrent(job, 'A', 'A', false)).toBe(true);
    expect(analysisOverlayIsCurrent(job, 'A', 'B', false)).toBe(false);
    expect(analysisOverlayIsCurrent(job, null, 'A', false)).toBe(false);
    expect(analysisOverlayIsCurrent({ ...job, stale: true }, 'A', 'A', false)).toBe(false);
    expect(analysisOverlayIsCurrent(job, 'A', 'A', true)).toBe(false);
    for (const status of ['queued', 'running', 'failed', 'cancelled']) expect(analysisOverlayIsCurrent({ ...job, status }, 'A', 'A', false)).toBe(false);
  });
  it('uses a finite middle colour for uniform ambient and clamps extreme values', () => {
    expect(analysisColor(25, 25, 25)).toBe('hsl(120 90% 50%)');
    expect(analysisColor(74.99999999999994, 74.9999999999999, 75)).toBe('hsl(120 90% 50%)');
    expect(analysisColor(-100, 25, 50)).toBe('hsl(240 90% 50%)');
    expect(analysisColor(100, 25, 50)).toBe('hsl(0 90% 50%)');
  });
});
