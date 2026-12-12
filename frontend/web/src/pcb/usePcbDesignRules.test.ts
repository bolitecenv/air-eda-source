import { describe, expect, it } from 'vitest';
import { resolveRouteClearance, type DesignRulesConfig } from './usePcbDesignRules';

function makeConfig(overrides: Partial<DesignRulesConfig> = {}): DesignRulesConfig {
  return {
    preset: 'JLCPCB 2-layer',
    min_clearance: 1.5,
    min_edge_clearance: 2.0,
    min_via_clearance: 2.0,
    min_via_hole_clearance: 2.0,
    min_via_track_clearance: 2.0,
    min_via_pad_clearance: 2.0,
    default_via_diameter: 6.0,
    default_via_drill: 3.0,
    min_via_diameter: 5.0,
    min_via_drill: 3.0,
    min_track_width: 1.5,
    default_track_width: 2.0,
    default_pour_clearance: 2.5,
    ...overrides,
  };
}

describe('resolveRouteClearance', () => {
  it('returns 0 when config is missing or min_clearance is non-positive', () => {
    expect(resolveRouteClearance(null, 'BTN2')).toBe(0);
    expect(resolveRouteClearance(makeConfig({ min_clearance: 0 }), 'BTN2')).toBe(0);
  });

  it('returns base min_clearance when no net classes apply', () => {
    expect(resolveRouteClearance(makeConfig({ min_clearance: 1.5 }), 'BTN2')).toBe(1.5);
  });

  it('resolves matching wildcard net classes by ascending priority and falls back to Default last', () => {
    const config = makeConfig({
      min_clearance: 1.5,
      net_classes: [
        { name: 'Default', priority: 0, clearance: 2.0 },
        { name: 'Power', priority: 10, clearance: 3.5 },
        { name: 'HighVoltage', priority: 1, clearance: 6.0 },
        { name: 'Tight', priority: 5, clearance: 1.0 },
      ],
      net_class_assignments: [
        { pattern: 'PWR_*', net_class: 'Power' },
        { pattern: 'HV?', net_class: 'HighVoltage' },
        { pattern: 'PWR_HV*', net_class: 'HighVoltage' },
        { pattern: 'SIG_*', net_class: 'Tight' },
      ],
    });

    // Assigned class wins over Default even when Default has priority 0.
    expect(resolveRouteClearance(config, 'PWR_3V3')).toBe(3.5);
    // Lower priority (1 < 10) wins when multiple classes match.
    expect(resolveRouteClearance(config, 'PWR_HV1')).toBe(6.0);
    expect(resolveRouteClearance(config, 'HV2')).toBe(6.0);
    // Class clearance never drops below min_clearance.
    expect(resolveRouteClearance(config, 'SIG_SPI')).toBe(1.5);
    // Unmatched net falls back to Default.
    expect(resolveRouteClearance(config, 'BTN2')).toBe(2.0);
    expect(resolveRouteClearance(config, null)).toBe(2.0);
  });
});
