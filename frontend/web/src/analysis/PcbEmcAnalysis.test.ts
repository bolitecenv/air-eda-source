import { describe, it, expect } from 'vitest';
import { relativeFieldDb } from './PcbEmcAnalysis';
describe('far-field amplitude scale', () => {
  it('uses 20log10 for field amplitude and bounds nulls', () => {
    expect(relativeFieldDb(1, 1)).toBe(0);
    expect(relativeFieldDb(0.1, 1)).toBeCloseTo(-20);
    expect(relativeFieldDb(0, 1)).toBe(-40);
    expect(relativeFieldDb(0, 0)).toBe(-40);
  });
});

import { meshCheckLabel, type MeshCheck } from './EmcConvergence';
describe('mesh convergence status', () => {
  it('does not promote old, incomplete or pending results', () => {
    expect(meshCheckLabel()).toBe('単一メッシュ・収束未確認');
    expect(meshCheckLabel({ state: 'incomplete' } as MeshCheck)).toBe('収束確認が未完了');
    expect(meshCheckLabel({ state: 'running' } as MeshCheck)).toBe('メッシュ収束を確認中');
    expect(meshCheckLabel({ state: 'not_converged' } as MeshCheck)).toBe('未収束');
    expect(meshCheckLabel({ state: 'converged' } as MeshCheck)).toBe('導体接続未検証・収束未確認');
    expect(meshCheckLabel({ state: 'converged', levels: [{ topology_check: { resolved: true } }] } as MeshCheck)).toBe('給電寸法未検証・収束未確認');
    expect(meshCheckLabel({ state: 'converged', levels: [{ topology_check: { resolved: true }, port_model: { resolved: true } }] } as MeshCheck)).toBe('メッシュ比較基準内');
    expect(meshCheckLabel({ state: 'converged', levels: [{ topology_check: { resolved: false } }] } as MeshCheck)).toBe('導体接続未検証・収束未確認');
  });
});
