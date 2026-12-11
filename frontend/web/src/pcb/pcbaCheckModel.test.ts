import { describe, expect, it } from 'vitest';
import {
  extractSpatialIssueMarkers,
  filterPcbaIssues,
  formatPcbaIssueRow,
  groupPcbaIssues,
  pcbaCodeMeta,
} from './pcbaCheckModel';
import type { DrcIssue } from './types';

describe('pcbaCheckModel', () => {
  const sampleIssues: DrcIssue[] = [
    {
      code: 'PCBA_THERMAL_PAD_PASTE',
      severity: 'info',
      message: 'U6.57 split into 4 windowpanes',
      location: { x: 345, y: 380 },
    },
    {
      code: 'PCBA_SOLDER_MASK_BRIDGE',
      severity: 'warning',
      message: 'U10.1-U10.2 mask web 0.05mm',
      location: { x: 180, y: 563.5 },
    },
    {
      code: 'PCBA_UNPLACED_PART',
      severity: 'error',
      message: 'R99 not placed',
    },
    {
      code: 'PCBA_SMD_EDGE_CLEARANCE',
      severity: 'error',
      message: 'Pad U6.1 near edge',
      location: { x: 345.1, y: 380.2 },
    },
    {
      code: 'PCBA_SOLDER_MASK_BRIDGE',
      severity: 'warning',
      message: 'U11.1-U11.2 mask web 0.05mm',
      location: { x: 345, y: 563.5 },
    },
  ];

  it('filters by all, actionable issues, and exact severity', () => {
    expect(filterPcbaIssues(sampleIssues, 'all')).toHaveLength(5);
    expect(filterPcbaIssues(sampleIssues, 'issues').map((i) => i.severity)).toEqual([
      'warning',
      'error',
      'error',
      'warning',
    ]);
    expect(filterPcbaIssues(sampleIssues, 'error')).toHaveLength(2);
    expect(filterPcbaIssues(sampleIssues, 'warning')).toHaveLength(2);
    expect(filterPcbaIssues(sampleIssues, 'info')).toHaveLength(1);
  });

  it('groups by code sorted by severity then count', () => {
    const groups = groupPcbaIssues(sampleIssues);
    expect(groups.map((g) => g.code)).toEqual([
      'PCBA_SMD_EDGE_CLEARANCE',
      'PCBA_UNPLACED_PART',
      'PCBA_SOLDER_MASK_BRIDGE',
      'PCBA_THERMAL_PAD_PASTE',
    ]);
    expect(groups[2].issues).toHaveLength(2);
    expect(pcbaCodeMeta('PCBA_TOMBSTONE_THERMAL_IMBALANCE').label).toBe('熱容量不均衡');
  });

  it('extracts spatial markers, skips unplaced items, and merges colocated points elevating error', () => {
    const markers = extractSpatialIssueMarkers(sampleIssues, 0.5);
    // R99 has no (x, y); U6.57 info + U6.1 error merge into one marker elevated to error
    expect(markers).toHaveLength(3);
    const merged = markers.find((m) => Math.abs(m.x - 345) < 1 && Math.abs(m.y - 380) < 1);
    expect(merged).toBeDefined();
    expect(merged?.count).toBe(2);
    expect(merged?.severity).toBe('error');
    expect(merged?.primaryIssue.code).toBe('PCBA_SMD_EDGE_CLEARANCE');
    // Highest severity sorted last so SVG paints errors on top
    expect(markers[markers.length - 1].severity).toBe('error');
  });

  it('formats verbose PCBA backend messages into compact 1-line CAD rows', () => {
    expect(
      formatPcbaIssueRow({
        code: 'PCBA_POLARIZED_ORIENTATION_UNVERIFIED',
        severity: 'warning',
        message:
          'Polarized part MCU1/Y1 (Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm, no LCSC ID) rotation offset (0°) is unverified and not verified against EasyEDA/JLCPCB',
      }),
    ).toEqual({
      target: 'Y1',
      sub: '3225-4Pin',
      metric: '0° (未確認)',
    });

    expect(
      formatPcbaIssueRow({
        code: 'PCBA_SOLDER_MASK_BRIDGE',
        severity: 'warning',
        message:
          'Solder mask web between U10.1 and U10.2 is 0.050 mm (< 0.08 mm minimum; bridge risk)',
      }),
    ).toEqual({
      target: 'U10.1–U10.2',
      sub: '基準 0.08 mm',
      metric: '0.050 mm',
    });

    expect(
      formatPcbaIssueRow({
        code: 'PCBA_TOMBSTONE_THERMAL_IMBALANCE',
        severity: 'warning',
        message:
          '2-pin SMD part R6 has asymmetric thermal mass between pads (solid pour: false/false, max trace: 0.16/0.50 mm; tombstone risk)',
      }),
    ).toEqual({
      target: 'R6',
      sub: '配線幅非対称',
      metric: '0.16 / 0.50 mm',
    });

    expect(
      formatPcbaIssueRow({
        code: 'PCBA_FINE_PITCH_FIDUCIAL',
        severity: 'info',
        message:
          'front face has fine-pitch IC(s) (<= 0.55 mm pitch) with 0 fiducial marker(s); >= 2 diagonal fiducials recommended',
      }),
    ).toEqual({
      target: '表面',
      sub: '基準 >= 2個 (対角)',
      metric: '0 個',
    });

    expect(
      formatPcbaIssueRow({
        code: 'PCBA_THERMAL_PAD_PASTE',
        severity: 'info',
        message:
          'Large exposed pad U6.57 (3.20x3.20 mm) segmented into 4 stencil windowpanes (62.0% paste coverage)',
      }),
    ).toEqual({
      target: 'U6.57',
      sub: '3.20x3.20 mm',
      metric: '4分割 · 62%',
    });
  });

  it('localizes PCBA labels, categories, and rows to English', () => {
    const enMeta = pcbaCodeMeta('PCBA_TOMBSTONE_THERMAL_IMBALANCE', 'en');
    expect(enMeta.label).toBe('Thermal mass imbalance');
    expect(enMeta.category).toBe('Reflow');

    expect(
      formatPcbaIssueRow(
        {
          code: 'PCBA_POLARIZED_ORIENTATION_UNVERIFIED',
          severity: 'warning',
          message:
            'Polarized part MCU1/Y1 (Crystal:Crystal_SMD_3225-4Pin_3.2x2.5mm, no LCSC ID) rotation offset (0°) is unverified and not verified against EasyEDA/JLCPCB',
        },
        'en',
      ),
    ).toEqual({
      target: 'Y1',
      sub: '3225-4Pin',
      metric: '0° (unverified)',
    });

    expect(
      formatPcbaIssueRow(
        {
          code: 'PCBA_FINE_PITCH_FIDUCIAL',
          severity: 'info',
          message:
            'front face has fine-pitch IC(s) (<= 0.55 mm pitch) with 0 fiducial marker(s); >= 2 diagonal fiducials recommended',
        },
        'en',
      ),
    ).toEqual({
      target: 'Top',
      sub: 'min >= 2 (diagonal)',
      metric: '0',
    });
  });
});
